// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of the projects, and the checks of what declares one.

use serde::{Deserialize, Serialize};

use super::{Issue, present, single_line};
use crate::language::tr;

const NOTE_MAX_CHARS: usize = 300;
const COMMAND_MAX_CHARS: usize = 500;

/// A declared project, as the snapshot lists it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectSummary {
    pub name: String,
    pub path: String,
}

/// A project Atlas can launch agents in.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoView {
    pub name: String,
    pub path: String,
    /// Ticket prefixes that belong to this project: `CAIRN` sends `CAIRN-123` here.
    pub ticket_prefixes: Vec<String>,
    /// Branch new work starts from, fetched from origin first; none means the branch checked out.
    pub base_branch: Option<String>,
    /// The project's memory: what the master taught an agent once and every later agent should know.
    pub notes: Vec<String>,
    /// Shell command that installs the dependencies, run in each worktree Atlas creates.
    pub setup: Option<String>,
    /// Shell command that runs the application, for the master to try the work of an agent.
    pub preview: Option<String>,
}

/// A declared project, as the settings list it.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    pub name: String,
    pub path: String,
    /// URL of the `origin` remote, without the credentials it may carry; none when there is none.
    pub remote_url: Option<String>,
    /// Branch new work starts from; none means the branch checked out.
    pub base_branch: Option<String>,
    /// Agents on the board that work in the project, as their main repository or another one.
    pub agent_count: u32,
    /// The project's memory: what the master taught an agent once and every later agent should know.
    pub notes: Vec<String>,
}

/// One line of a project's memory.
pub fn parse_repo_note(note: &str) -> Result<String, String> {
    single_line(note, NOTE_MAX_CHARS)
}

/// A command Atlas runs for a project.
pub fn parse_repo_command(command: &str) -> Result<String, String> {
    single_line(command, COMMAND_MAX_CHARS)
}

fn is_ticket_prefix(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(|first| first.is_ascii_alphabetic())
        && chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// Body of `POST /api/repos`: a folder the master picked.
#[derive(Debug, Clone, Deserialize)]
pub struct ProjectFolderInput {
    pub path: String,
}

/// A project as the master or the orchestrator declares it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoInput {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub ticket_prefixes: Vec<String>,
    #[serde(default)]
    pub base_branch: Option<String>,
    /// Notes to add to the project's memory; the ones it already holds are kept.
    #[serde(default)]
    pub notes: Vec<String>,
    /// Command that installs the dependencies in a new worktree; absent keeps the current one, null removes it.
    #[serde(default, deserialize_with = "present")]
    pub setup: Option<Option<String>>,
    /// Command that runs the application, for the master to try the work of an agent; as `setup`.
    #[serde(default, deserialize_with = "present")]
    pub preview: Option<Option<String>>,
}

impl RepoInput {
    /// The input trimmed and checked, or what is wrong with it.
    pub fn validated(mut self) -> Result<Self, Vec<Issue>> {
        let mut issues = Vec::new();
        self.name = self.name.trim().to_owned();
        self.path = self.path.trim().to_owned();
        let is_name_valid = !self.name.is_empty()
            && self
                .name
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-'));
        if !is_name_valid {
            issues.push(Issue::new(
                "name",
                &tr!(
                    "nom : lettres, chiffres, point, tiret, souligné",
                    "name: letters, digits, dot, dash, underscore"
                ),
            ));
        }
        if self.path.is_empty() {
            issues.push(Issue::new("path", &tr!("chemin vide", "empty path")));
        }
        self.ticket_prefixes = self
            .ticket_prefixes
            .iter()
            .map(|prefix| prefix.trim().to_owned())
            .collect();
        if !self.ticket_prefixes.iter().all(|prefix| is_ticket_prefix(prefix)) {
            issues.push(Issue::new(
                "ticketPrefixes",
                &tr!(
                    "préfixe : une lettre puis lettres, chiffres ou souligné",
                    "prefix: a letter then letters, digits or underscore"
                ),
            ));
        }
        self.base_branch = self.base_branch.map(|branch| branch.trim().to_owned());
        if self.base_branch.as_deref() == Some("") {
            issues.push(Issue::new("baseBranch", &tr!("branche vide", "empty branch")));
        }
        let mut notes = Vec::new();
        for note in &self.notes {
            match parse_repo_note(note) {
                Ok(note) => notes.push(note),
                Err(reason) => issues.push(Issue::new("notes", reason)),
            }
        }
        self.notes = notes;
        for (name, command) in [("setup", &mut self.setup), ("preview", &mut self.preview)] {
            if let Some(Some(command)) = command {
                match parse_repo_command(command) {
                    Ok(parsed) => *command = parsed,
                    Err(reason) => issues.push(Issue::new(name, reason)),
                }
            }
        }
        if issues.is_empty() { Ok(self) } else { Err(issues) }
    }
}
