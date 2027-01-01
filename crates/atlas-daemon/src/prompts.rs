// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What Atlas tells an agent session: its first prompt, the context its hooks inject and the brief
//! of each step. Pure text built from the agent's record, so it can be read and tested on its own.

use atlas_link::Channel;

use crate::brick::{Brick, NOTE_SECTION};
use crate::contract::{RepoView, StepState};
use crate::language;
use crate::store::{AgentRecord, StepRecord};
use crate::text::to_command_line_text;
use crate::workflow::{describe_path, looping_review, render_command};

pub const NO_BRANCH_NOTICE: &str = "You have no branch yet: this work is about code that already exists elsewhere. Before reading or changing the code, find the branch to take over (for a merge request: its source branch, and its target branch as the base) then call work_on_branch. Atlas settles you there.";
/// An agent asked for the reference of its ticket would otherwise make one up, down to the title of
/// the merge request.
const NO_TICKET_NOTICE: &str = "This work has no ticket: no reference in the commits, the branch or the title of the merge request, even when the convention of the repository ends with one, unless the user or the code gives you a real one. Never make one up, and do not mention its absence.";
pub const NEW_STEP_PROMPT: &str =
    "New Atlas step: call next_step of the atlas MCP server for its instructions, then do it.";
/// First prompt of a session reopened to hand it a message: the message itself comes through the
/// start hook, since a command line can neither hold several lines nor quote them on Windows.
pub const PENDING_MESSAGE_PROMPT: &str = "Your session was reopened with a message for you, given in the context of this session start: read it and act on it.";
pub const RESUME_PROMPT: &str = "Your session was reopened. Call next_step of the atlas MCP server to find your step, check the real state of the folder (git status, git log), then resume where the work stopped.";

/// Standing rules handed to every session at its start: how an agent works inside Atlas, whatever the step.
const WORKING_RULES: &str = include_str!("../assets/working-rules.txt");

/// The standing rules, naming the folder of the channel: an agent must keep out of the one its own
/// Atlas writes to.
fn working_rules(channel: Channel) -> String {
    WORKING_RULES.trim_end().replace("{home}", &channel.home_path())
}

/// The briefs are in English whatever the user speaks: this line is what makes the agent write
/// to him in his language. Given at the start of a session and again with each step, since the
/// user can change language while a session is open.
fn language_rule() -> String {
    let language = language::name();
    format!(
        "The user reads {language}: write to him in {language} (what you say in this terminal, your questions, a plan or a report he reads). Code, commits and merge requests follow the conventions of the repository."
    )
}

/// The folders of an agent whose work spans several repositories, the main one first: project,
/// folder, branch and base. None for an agent with a single folder, which its own line describes.
fn working_folders(agent: &AgentRecord) -> Vec<WorkingFolder<'_>> {
    if agent.workspaces.is_empty() {
        return Vec::new();
    }
    let main = WorkingFolder {
        project: &agent.repo_name,
        path: &agent.worktree_path,
        branch: &agent.branch,
        base_branch: &agent.base_branch,
    };
    let others = agent.workspaces.iter().map(|workspace| WorkingFolder {
        project: &workspace.repo_name,
        path: &workspace.worktree_path,
        branch: &workspace.branch,
        base_branch: &workspace.base_branch,
    });
    std::iter::once(main).chain(others).collect()
}

struct WorkingFolder<'a> {
    project: &'a str,
    path: &'a str,
    branch: &'a str,
    base_branch: &'a str,
}

impl WorkingFolder<'_> {
    fn branch_text(&self) -> String {
        if self.branch.is_empty() {
            "without a branch".to_owned()
        } else {
            format!("branch {}", self.branch)
        }
    }
}

fn working_folder_lines(agent: &AgentRecord) -> Vec<String> {
    working_folders(agent)
        .iter()
        .enumerate()
        .map(|(index, folder)| {
            let rank = if index == 0 { ", main" } else { "" };
            format!(
                "Working folder (project {}{rank}): {}, {} (base {})",
                folder.project,
                folder.path,
                folder.branch_text(),
                folder.base_branch
            )
        })
        .collect()
}

/// The ticket and the title of an agent, each cut on its own: a long ticket must not hide the title.
fn command_line_name(agent: &AgentRecord) -> String {
    let title = to_command_line_text(&agent.title);
    match agent.ticket() {
        Some(ticket) => format!("{} ({title})", to_command_line_text(ticket)),
        None => title,
    }
}

/// First prompt of a fresh session: it only sends the agent to `next_step`.
pub fn launch_prompt(agent: &AgentRecord) -> String {
    // One line, and no double quote on Windows: the prompt is a command-line argument.
    format!(
        "You are an Atlas agent in charge of {}. Now call the next_step tool of the atlas MCP server and follow its instructions.",
        command_line_name(agent)
    )
}

/// Every repository of a work that spans several, for a review that reads them together. `since`
/// bounds a later pass in the other repositories: the range of the command only names the main one.
fn linked_repos_line(agent: &AgentRecord, since: Option<&str>) -> String {
    let repos: Vec<String> = working_folders(agent)
        .iter()
        .enumerate()
        .map(|(index, folder)| {
            let range = since
                .filter(|_| index > 0)
                .map(|since| format!(", commits since {since}"))
                .unwrap_or_default();
            format!(
                "{} (project {}, {}, base {}{range})",
                folder.path,
                folder.project,
                folder.branch_text(),
                folder.base_branch
            )
        })
        .collect();
    if repos.is_empty() {
        return String::new();
    }
    format!(
        "The work spans several repositories, to review together: {}.",
        repos.join(" ; ")
    )
}

/// The last pass of the brick of a later pass that recorded the commit it read.
fn previous_pass<'a>(agent: &'a AgentRecord, step: &StepRecord) -> Option<&'a StepRecord> {
    agent
        .steps
        .iter()
        .rev()
        .find(|other| other.brick_id == step.brick_id && other.state == StepState::Done && other.head_sha.is_some())
        .filter(|_| step.pass > 1)
}

/// The commit a later pass would start from, still to be found in the history.
pub(crate) fn previous_review_head<'a>(agent: &'a AgentRecord, step: &StepRecord) -> Option<&'a str> {
    previous_pass(agent, step)?.head_sha.as_deref()
}

/// The slash command a brick starts from, as if the user had typed it. `reviewed_head` is the
/// `previous_review_head` the history still holds: without it, a later pass reads the whole work.
pub fn command_prompt(
    agent: &AgentRecord,
    step: &StepRecord,
    brick: &Brick,
    command: &str,
    reviewed_head: Option<&str>,
) -> String {
    let need = agent
        .steps
        .iter()
        .rev()
        .find_map(|other| other.output.as_ref()?.get("need").filter(|need| !need.is_empty()));
    let is_later_pass = step.pass > 1;
    // Passes after the first only re-read what the correction changed.
    let range = match reviewed_head {
        Some(head) => format!("the commits {head}..HEAD"),
        // Its folder stands on the base: HEAD holds nothing of the merge request.
        _ if agent.branch.is_empty() => match agent.merge_requests.first() {
            Some(merge_request) => format!(
                "the merge request {} (every commit, not only the last one)",
                merge_request.url
            ),
            None => "the commit HEAD".to_owned(),
        },
        _ => format!(
            "the branch {} (every commit since its base, not only the last one)",
            agent.branch
        ),
    };
    let default_need = agent.full_name();
    let fail_on: Vec<&str> = brick
        .fail_on
        .iter()
        .flatten()
        .map(|severity| severity.as_str())
        .collect();
    let pass_note = match reviewed_head {
        _ if !is_later_pass => String::new(),
        Some(_) => format!(
            "Pass {}: before reviewing, call next_step of the atlas MCP server for the report of the previous pass, check that its findings are closed, and review nothing outside this range. What you hand in is about the whole work all the same: complete the previous report instead of replacing it.",
            step.pass
        ),
        None => format!(
            "Pass {}: the previous pass cannot be found in the history (rewritten or unknown), so this pass reviews the whole work. Before reviewing, call next_step of the atlas MCP server for the findings of the previous pass and check that they are closed.",
            step.pass
        ),
    };
    let since = reviewed_head
        .and_then(|_| previous_pass(agent, step))
        .and_then(|pass| pass.ended_at.as_deref());
    render_command(
        command,
        &[
            ("range", &range),
            ("worktree", &agent.worktree_path),
            ("branch", &agent.branch),
            ("base", &agent.base_branch),
            ("ticket", &to_command_line_text(agent.ticket().unwrap_or_default())),
            ("title", &to_command_line_text(&agent.title)),
            (
                "need",
                &to_command_line_text(need.map_or(default_need.as_str(), String::as_str)),
            ),
            ("failOn", &fail_on.join(", ")),
            ("passNote", &pass_note),
            ("repos", &linked_repos_line(agent, since)),
            (
                "mrUrl",
                agent
                    .merge_requests
                    .first()
                    .map_or("", |merge_request| &merge_request.url),
            ),
        ],
    )
}

/// The sections of the agent's file a brick reads, ready to hand to its session.
/// Stands for a section of the case file the session already holds, so a shared session is not
/// handed the same text at every step.
pub const SECTION_HELD_NOTICE: &str = "Already in this conversation: given or written earlier in this session. If it is no longer in your context, call next_step with full set to true.";

/// The case file of a step; a section of `held` is named but not repeated.
fn dossier_lines(agent: &AgentRecord, brick: &Brick, held: &[String]) -> Vec<String> {
    // The user's own words go to every step: no brick can do its work against them.
    let mut lines: Vec<String> = match agent.note.as_deref().filter(|note| !note.is_empty()) {
        Some(note) => vec!["## Note of the user".to_owned(), note.to_owned()],
        None => Vec::new(),
    };
    for section in brick.reads.iter().filter(|section| *section != NOTE_SECTION) {
        let Some(source) = agent
            .steps
            .iter()
            .rev()
            .find(|step| step.brick_id == *section && step.is_finished())
        else {
            continue;
        };
        let pass = if source.pass > 1 {
            format!(", pass {}", source.pass)
        } else {
            String::new()
        };
        lines.push(format!("## {}{pass}", source.name));
        if held.contains(section) {
            lines.push(SECTION_HELD_NOTICE.to_owned());
            continue;
        }
        match &source.output {
            Some(output) => lines.extend(output.iter().map(|(field, value)| format!("{field}: {value}"))),
            None => lines.push(
                "Done outside Atlas: its result is to be read where it is, according to the note of the user (the merge request, its comments, the code)."
                    .to_owned(),
            ),
        }
    }
    lines
}

/// The rule that moves the ticket of the launch on entering a brick that stands for a stage of it:
/// written once here, for every brick that declares a `ticketStatus`.
fn ticket_status_lines(agent: &AgentRecord, brick: &Brick) -> Vec<String> {
    let (Some(status), Some(ticket)) = (brick.ticket_status, agent.ticket()) else {
        return Vec::new();
    };
    vec![
        String::new(),
        "Ticket, before the work of the step:".to_owned(),
        format!(
            "This step stands for the stage {} of the ticket {ticket}. Move the ticket to that status only when all of these hold; otherwise leave it as it is and go on, without blocking and without guessing:",
            status.describe()
        ),
        "1. An MCP server of the forge that holds the ticket is available in this session.".to_owned(),
        format!("2. That server finds the ticket {ticket}, the reference of the launch."),
        "3. Exactly one of the statuses the forge offers this ticket matches this stage. None or several: no update.".to_owned(),
        "4. The ticket is not already at this stage or past it (in review, done, closed, cancelled): a ticket never moves backwards.".to_owned(),
        "Never move it to a done or closed status: only the merge closes a ticket. Change nothing else of the ticket.".to_owned(),
    ]
}

/// What `next_step` hands the agent: where it stands, its file, the instructions and the fields to return.
/// `held` names the sections of the file its session already holds.
pub fn step_brief(agent: &AgentRecord, step: &StepRecord, brick: &Brick, held: &[String]) -> String {
    let review = looping_review(brick);
    let mut lines = vec![
        format!("Step: {}", step.name),
        format!("Workflow: {}", describe_path(agent)),
    ];
    lines.extend(working_folder_lines(agent));
    lines.extend(
        agent
            .merge_requests
            .iter()
            .map(|merge_request| format!("Merge request: {}", merge_request.url)),
    );
    if agent.branch.is_empty() && brick.requires_clean_tree {
        lines.extend([String::new(), NO_BRANCH_NOTICE.to_owned()]);
    }
    if let Some(review) = review {
        let fail_on: Vec<&str> = review.fail_on.iter().map(|severity| severity.as_str()).collect();
        let limit = review
            .max_passes
            .map(|limit| format!(" of {limit}"))
            .unwrap_or_default();
        lines.push(format!(
            "Review pass {}{limit}, threshold: {}",
            step.pass,
            fail_on.join(", ")
        ));
    }
    let dossier = dossier_lines(agent, brick, held);
    if !dossier.is_empty() {
        lines.extend([String::new(), "Case file:".to_owned()]);
        lines.extend(dossier);
    }
    lines.extend(ticket_status_lines(agent, brick));
    lines.extend([
        String::new(),
        "Instructions:".to_owned(),
        brick.instructions.trim().to_owned(),
        String::new(),
        "To hand in through fields of complete_step, once the step is done and checked:".to_owned(),
    ]);
    lines.extend(
        brick
            .expected_fields()
            .into_iter()
            .map(|(field, expected)| format!("- {field}: {expected}")),
    );
    if review.is_some() {
        lines.push("- and findingsAboveThreshold: the number of findings at the threshold.".to_owned());
    }
    lines.extend([String::new(), language_rule()]);
    lines.join("\n")
}

/// What earlier sessions learnt about the agent's projects, so this one does not ask again.
fn project_memory_lines(agent: &AgentRecord, global_notes: &[String], repos: &[RepoView]) -> Vec<String> {
    let mut lines = Vec::new();
    if !global_notes.is_empty() {
        lines.push("To know for all the projects, at the request of the user:".to_owned());
        lines.extend(global_notes.iter().map(|note| format!("- {note}")));
    }
    let is_agent_repo = |repo: &RepoView| {
        repo.path == agent.repo_path
            || agent
                .workspaces
                .iter()
                .any(|workspace| workspace.repo_path == repo.path)
    };
    for repo in repos
        .iter()
        .filter(|repo| is_agent_repo(repo) && !repo.notes.is_empty())
    {
        lines.push(format!(
            "To know about the project {}, learnt during earlier works:",
            repo.name
        ));
        lines.extend(repo.notes.iter().map(|note| format!("- {note}")));
    }
    lines
}

/// The names request_repo takes, so an agent can tell which repositories a ticket is about.
fn declared_projects_line(repos: &[RepoView]) -> String {
    let names: Vec<&str> = repos.iter().map(|repo| repo.name.as_str()).collect();
    if names.is_empty() {
        "Declared projects: none.".to_owned()
    } else {
        format!("Declared projects: {}.", names.join(", "))
    }
}

/// SessionStart context: who the session is, where it stands in its workflow, its projects' memory and the standing rules.
pub fn session_start_brief(
    agent: &AgentRecord,
    current: Option<(&StepRecord, &Brick)>,
    global_notes: &[String],
    repos: &[RepoView],
) -> String {
    let mut lines = vec![format!("You are the Atlas agent in charge of {}.", agent.full_name())];
    if agent.ticket().is_none() {
        lines.push(NO_TICKET_NOTICE.to_owned());
    }
    if !agent.workspaces.is_empty() {
        lines.extend(working_folder_lines(agent).into_iter().map(|line| format!("{line}.")));
    } else if agent.branch.is_empty() {
        lines.push(format!(
            "Working folder: {}, without a branch for now (base {}). Nothing is committed there; work_on_branch settles you on an existing branch if the work must change code.",
            agent.worktree_path, agent.base_branch
        ));
    } else {
        lines.push(format!(
            "Working folder: {}, branch {} (base {}).",
            agent.worktree_path, agent.branch, agent.base_branch
        ));
    }
    lines.push(format!("Your workflow: {}", describe_path(agent)));
    lines.push(declared_projects_line(repos));
    lines.extend(project_memory_lines(agent, global_notes, repos));
    if let Some((step, brick)) = current {
        lines.push(format!(
            "This session serves the step {}. Other sessions do the others: you only have the case file handed by next_step.",
            step.name
        ));
        if brick.command.is_some() {
            lines.push(
                "It starts with a command: once its work is done, call next_step of the atlas MCP server, then complete_step."
                    .to_owned(),
            );
        }
    }
    lines.push(working_rules(atlas_link::CHANNEL));
    lines.push(language_rule());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_working_rules_keep_an_agent_out_of_the_folder_of_its_channel() {
        for (channel, folder) in [(Channel::Stable, "(~/.atlas)"), (Channel::Beta, "(~/.atlas-beta)")] {
            let rules = working_rules(channel);
            assert!(rules.contains(folder), "{rules}");
            assert!(!rules.contains("{home}"), "{rules}");
        }
    }
    use crate::catalogue::tests::shipped_catalogue;
    use crate::fixtures::{assert_fixture, detached_agent, review_agent, sample_repos, step};
    use crate::text::COMMAND_LINE_TEXT_CHARS;

    /// Windows rewrites a double quote on a command line: a pinned command-line prompt holds none.
    fn same_on_every_system(agent: AgentRecord) -> AgentRecord {
        AgentRecord {
            title: agent.title.replace('"', "'"),
            ..agent
        }
    }

    #[test]
    fn sends_a_fresh_session_to_next_step_on_one_line() {
        assert_fixture(
            &launch_prompt(&same_on_every_system(review_agent())),
            "launch-prompt.txt",
        );
    }

    #[test]
    fn keeps_the_quotes_and_percent_signs_of_a_title_where_the_command_line_takes_them() {
        let agent = AgentRecord {
            title: "Le \"compte\" à 50%".to_owned(),
            ..review_agent()
        };
        let expected = if cfg!(windows) {
            "(Le 'compte' à 50 percent)"
        } else {
            "(Le \"compte\" à 50%)"
        };
        let prompt = launch_prompt(&agent);
        assert!(prompt.contains(expected), "{prompt}");
    }

    #[test]
    fn fits_the_ticket_the_title_and_the_need_of_a_command_on_one_bounded_line() {
        let mut agent = AgentRecord {
            ticket_ref: "SHOP\u{1b}-12\n\"é\" 5%".to_owned(),
            title: "t".repeat(400),
            ..review_agent()
        };
        let need = format!("Un \"été\"\u{7}\tà 5% {}", "n".repeat(400));
        agent.steps[0].output = Some([("need".to_owned(), need)].into_iter().collect());
        let catalogue = shipped_catalogue();
        let prompt = command_prompt(
            &agent,
            &agent.steps[5],
            &catalogue["review"],
            "/x {ticket}|{title}|{need}|",
            None,
        );
        let fields: Vec<&str> = prompt.trim_start_matches("/x ").split('|').collect();
        let (ticket, need) = if cfg!(windows) {
            ("SHOP-12 'é' 5 percent", "Un 'été' à 5 percent n")
        } else {
            ("SHOP-12 \"é\" 5%", "Un \"été\" à 5% n")
        };
        assert_eq!(fields[0], ticket);
        assert_eq!(fields[1], "t".repeat(COMMAND_LINE_TEXT_CHARS));
        assert!(fields[2].starts_with(need), "{prompt}");
        assert_eq!(fields[2].chars().count(), COMMAND_LINE_TEXT_CHARS);
        assert!(!prompt.chars().any(char::is_control), "{prompt}");
    }

    #[test]
    fn briefs_a_later_review_pass_with_its_file() {
        let (agent, catalogue) = (review_agent(), shipped_catalogue());
        assert_fixture(
            &step_brief(&agent, &agent.steps[5], &catalogue["review"], &[]),
            "step-brief-review.txt",
        );
    }

    #[test]
    fn names_without_repeating_a_section_the_session_already_holds() {
        let (agent, catalogue) = (review_agent(), shipped_catalogue());
        let review = &catalogue["review"];
        let full = step_brief(&agent, &agent.steps[5], review, &[]);
        let brief = step_brief(&agent, &agent.steps[5], review, &["qualification".to_owned()]);
        assert!(full.contains("need: Renommer le compte"), "{full}");
        assert!(!brief.contains("need: Renommer le compte"), "{brief}");
        assert!(
            brief.contains(&format!("## Qualification\n{SECTION_HELD_NOTICE}")),
            "{brief}"
        );
        assert!(brief.contains("findings: un finding"), "{brief}");
    }

    #[test]
    fn briefs_a_step_that_commits_without_a_branch_with_the_notice() {
        let (agent, catalogue) = (detached_agent(), shipped_catalogue());
        assert_fixture(
            &step_brief(&agent, &agent.steps[0], &catalogue["implementation"], &[]),
            "step-brief-detached.txt",
        );
    }

    #[test]
    fn starts_a_later_pass_from_the_fix_commits_only() {
        let (agent, catalogue) = (review_agent(), shipped_catalogue());
        let review = &catalogue["review"];
        let command = review.command.as_deref().expect("command");
        let reviewed_head = previous_review_head(&agent, &agent.steps[5]);
        assert_eq!(reviewed_head, Some("abc123"));
        assert_fixture(
            &command_prompt(&agent, &agent.steps[5], review, command, reviewed_head),
            "command-prompt-pass2.txt",
        );
    }

    #[test]
    fn reviews_the_whole_work_when_the_previous_head_is_gone() {
        let (agent, catalogue) = (review_agent(), shipped_catalogue());
        let review = &catalogue["review"];
        let command = review.command.as_deref().expect("command");
        let prompt = command_prompt(&agent, &agent.steps[5], review, command, None);
        assert!(prompt.contains("the branch fix/SHOP-12/renameShopAccount"), "{prompt}");
        assert!(
            !prompt.contains("abc123") && !prompt.contains("commits since"),
            "{prompt}"
        );
        assert_fixture(&prompt, "command-prompt-pass2-rewritten.txt");
    }

    #[test]
    fn starts_a_first_pass_without_a_branch_from_the_head_commit() {
        let (agent, catalogue) = (same_on_every_system(detached_agent()), shipped_catalogue());
        let review = &catalogue["review"];
        let first_pass = step("p1", "review", "Review", StepState::Current, "opus");
        let command = review.command.as_deref().expect("command");
        assert_eq!(previous_review_head(&agent, &first_pass), None);
        assert_fixture(
            &command_prompt(&agent, &first_pass, review, command, None),
            "command-prompt-pass1.txt",
        );
    }

    #[test]
    fn starts_a_first_pass_on_a_merge_request_without_its_branch_from_the_whole_of_it() {
        let catalogue = shipped_catalogue();
        let url = "https://github.com/team/shop/pull/7";
        let agent = AgentRecord {
            merge_requests: vec![crate::store::MergeRequestRecord {
                url: url.to_owned(),
                ..Default::default()
            }],
            ..detached_agent()
        };
        let first_pass = step("p1", "review", "Review", StepState::Current, "opus");
        let prompt = command_prompt(&agent, &first_pass, &catalogue["review"], "/deep-review {range}", None);
        assert!(
            prompt.starts_with(&format!("/deep-review the merge request {url} (every commit")),
            "{prompt}"
        );
    }

    #[test]
    fn tells_a_session_who_it_is_with_the_memory_of_its_projects_only() {
        let (agent, catalogue) = (review_agent(), shipped_catalogue());
        let brief = session_start_brief(
            &agent,
            Some((&agent.steps[5], &catalogue["review"])),
            &["Commits en anglais".to_owned()],
            &sample_repos(),
        );
        assert_fixture(&brief, "session-start-review.txt");
    }

    #[test]
    fn tells_a_session_without_a_ticket_not_to_make_one_up() {
        let agent = AgentRecord {
            ticket_ref: review_agent().title,
            ..review_agent()
        };
        let brief = session_start_brief(&agent, None, &[], &[]);
        assert!(brief.contains(NO_TICKET_NOTICE), "{brief}");
        assert!(!session_start_brief(&review_agent(), None, &[], &[]).contains(NO_TICKET_NOTICE));
    }

    #[test]
    fn tells_a_session_without_a_branch_how_to_get_one() {
        assert_fixture(
            &session_start_brief(&detached_agent(), None, &[], &[]),
            "session-start-detached.txt",
        );
    }
}
