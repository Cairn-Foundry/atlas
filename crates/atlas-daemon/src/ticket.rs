// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The stages of a ticket, and which status of a tracker stands for each: every team names its own.

use serde::{Deserialize, Serialize};

use crate::brick::TicketStatus;

/// In the order a ticket goes through them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    InProgress,
    InReview,
    /// Only the merge brings a ticket there.
    Done,
}

impl From<TicketStatus> for Stage {
    fn from(status: TicketStatus) -> Self {
        match status {
            TicketStatus::InProgress => Self::InProgress,
            TicketStatus::InReview => Self::InReview,
        }
    }
}

/// What a tracker says a status is for, whatever its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    New,
    Started,
    Done,
}

/// A status a ticket is in, or may be moved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// What the tracker moves a ticket by.
    pub id: String,
    pub name: String,
    /// None when the tracker does not say.
    pub category: Option<Category>,
}

const NEW: [&str; 16] = [
    "triage",
    "inbox",
    "next",
    "planned",
    "to do",
    "todo",
    "open",
    "new",
    "backlog",
    "ready",
    "ready for development",
    "selected for development",
    "à faire",
    "ouvert",
    "nouveau",
    "prêt",
];
const IN_PROGRESS: [&str; 10] = [
    "in progress",
    "doing",
    "in development",
    "in dev",
    "development",
    "started",
    "en cours",
    "en développement",
    "développement",
    "en cours de développement",
];
const IN_REVIEW: [&str; 11] = [
    "in review",
    "review",
    "code review",
    "in code review",
    "to review",
    "peer review",
    "en revue",
    "en review",
    "revue de code",
    "en relecture",
    "à relire",
];
const DONE: [&str; 9] = [
    "done",
    "closed",
    "completed",
    "complete",
    "resolved",
    "terminé",
    "terminée",
    "fermé",
    "résolu",
];

/// The name without the family a label may put before it: `status::in review`, `Status: in review`.
fn bare(name: &str) -> String {
    let name = name.rsplit(':').next().unwrap_or(name).to_lowercase();
    let words: Vec<&str> = name
        .split(|character: char| character.is_whitespace() || matches!(character, '-' | '_'))
        .filter(|word| !word.is_empty())
        .collect();
    words.join(" ")
}

/// Whether a name stands for work nobody started.
fn is_new(name: &str) -> bool {
    NEW.contains(&bare(name).as_str())
}

/// Whether a label tells where a ticket stands, rather than what it is about. `new` or `open` alone
/// may mean anything: only the family of the label tells.
pub fn is_status_label(name: &str) -> bool {
    stage_of(name).is_some() || (name.contains(':') && is_new(name))
}

/// The stage a name stands for,none for one that says nothing Atlas knows.
pub fn stage_of(name: &str) -> Option<Stage> {
    let name = bare(name);
    let is_in = |names: &[&str]| names.contains(&name.as_str());
    if is_in(&IN_PROGRESS) {
        Some(Stage::InProgress)
    } else if is_in(&IN_REVIEW) {
        Some(Stage::InReview)
    } else if is_in(&DONE) {
        Some(Stage::Done)
    } else {
        None
    }
}

/// The status that stands for `stage` among those a tracker offers: the only one its name tells,
/// else the only one of its category. None when nothing or several match: Atlas does not guess.
pub fn pick(stage: Stage, offered: &[Status]) -> Option<&Status> {
    let mut found: Vec<&Status> = offered
        .iter()
        .filter(|status| stage_of(&status.name) == Some(stage))
        .collect();
    if found.is_empty() {
        let category = match stage {
            Stage::InProgress => Category::Started,
            Stage::Done => Category::Done,
            Stage::InReview => return None,
        };
        found = offered
            .iter()
            .filter(|status| status.category == Some(category) && stage_of(&status.name).is_none())
            .collect();
    }
    found.pop().filter(|_| found.is_empty())
}

/// Whether a ticket in `current` may be moved to `stage`. It never goes backwards, and one that
/// stands somewhere Atlas does not know was put there by someone. `last` is the name of the status
/// Atlas gave it before.
pub fn may_move(current: &Status, stage: Stage, last: Option<&str>) -> bool {
    if current.category == Some(Category::Done) {
        return false;
    }
    match stage_of(&current.name) {
        Some(reached) => reached < stage,
        None => {
            current.category == Some(Category::New)
                || current.name.is_empty()
                || is_new(&current.name)
                || last == Some(current.name.as_str())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(name: &str, category: Option<Category>) -> Status {
        Status {
            id: format!("id of {name}"),
            name: name.to_owned(),
            category,
        }
    }

    #[test]
    fn finds_the_status_of_a_stage_by_its_name_then_by_what_the_tracker_says_it_is_for() {
        use Category::{Done, New, Started};
        let offered = [
            status("Backlog", Some(New)),
            status("En développement", Some(Started)),
            status("Code Review", Some(Started)),
            status("QA", Some(Started)),
            status("Livré", Some(Done)),
        ];
        let picked = |stage| pick(stage, &offered).map(|status| status.name.as_str());
        assert_eq!(picked(Stage::InProgress), Some("En développement"));
        assert_eq!(picked(Stage::InReview), Some("Code Review"));
        assert_eq!(picked(Stage::Done), Some("Livré"));
        let labels = [status("status::in-review", None), status("type: review", None)];
        assert_eq!(pick(Stage::InReview, &labels), None, "two match: nothing is guessed");
        assert_eq!(pick(Stage::InReview, &labels[..1]), Some(&labels[0]));
        let ends = [status("Livré", Some(Done)), status("Annulé", Some(Done))];
        assert_eq!(pick(Stage::Done, &ends), None);
    }

    #[test]
    fn moves_a_ticket_forwards_only_and_leaves_it_where_someone_put_it() {
        use Category::{Done, New, Started};
        for (current, stage, last, is_moved) in [
            (status("Backlog", None), Stage::InProgress, None, true),
            (status("", None), Stage::InProgress, None, true),
            (status("Triage", Some(New)), Stage::InReview, None, true),
            (status("In progress", Some(Started)), Stage::InReview, None, true),
            (status("In progress", Some(Started)), Stage::InProgress, None, false),
            (status("In review", Some(Started)), Stage::InProgress, None, false),
            (status("QA", Some(Started)), Stage::Done, None, false),
            (status("Chantier", Some(Started)), Stage::InReview, None, false),
            (
                status("Chantier", Some(Started)),
                Stage::InReview,
                Some("Chantier"),
                true,
            ),
            (status("Annulé", Some(Done)), Stage::Done, None, false),
        ] {
            assert_eq!(may_move(&current, stage, last), is_moved, "{current:?} {stage:?}");
        }
    }
}
