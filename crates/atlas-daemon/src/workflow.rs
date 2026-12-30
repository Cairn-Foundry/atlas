// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The rules of a workflow: which bricks may follow which, how review passes loop, when a session is shared.

use crate::language::tr;
use chrono::{DateTime, Utc};

use crate::brick::{Brick, CacheTtl, Effort, Severity};
use crate::catalogue::Catalogue;
use crate::clock::elapsed_ms;
use crate::contract::StepState;
use crate::error::{Error, Result};
use crate::store::{AgentRecord, StepRecord};
use crate::text::collapse_whitespace;

const MS_PER_MINUTE: i64 = 60_000;

pub fn require_brick<'a>(catalogue: &'a Catalogue, brick_id: &str) -> Result<&'a Brick> {
    catalogue.get(brick_id).ok_or_else(|| {
        Error::internal(tr!(
            "brique inconnue dans le catalogue : {brick_id}",
            "unknown brick in the catalogue: {brick_id}"
        ))
    })
}

/// Why `brick_ids` cannot be the steps of an agent, empty when it can. `before` holds the bricks
/// the agent already went through: they count for the dependencies of the new steps.
pub fn workflow_issues(catalogue: &Catalogue, brick_ids: &[String], before: &[String]) -> Vec<String> {
    let mut issues = Vec::new();
    let mut seen: Vec<&str> = before.iter().map(String::as_str).collect();
    for brick_id in brick_ids {
        let Some(brick) = catalogue.get(brick_id) else {
            let known: Vec<&str> = catalogue.keys().map(String::as_str).collect();
            issues.push(tr!(
                "brique inconnue : {brick_id}. Briques du catalogue : {}",
                "unknown brick: {brick_id}. Bricks of the catalogue: {}",
                known.join(", ")
            ));
            continue;
        };
        if brick.is_disabled {
            issues.push(tr!("brique désactivée : {brick_id}", "disabled brick: {brick_id}"));
        }
        if !brick.requires.is_empty() && !brick.requires.iter().any(|required| seen.contains(&required.as_str())) {
            issues.push(tr!(
                "{brick_id} doit venir après {}",
                "{brick_id} must come after {}",
                brick.requires.join(&tr!(" ou ", " or "))
            ));
        }
        seen.push(brick_id);
    }
    issues
}

/// The bricks of `default_steps` an agent goes through: those the master disabled are left out.
pub fn default_workflow(catalogue: &Catalogue, default_steps: &[String]) -> Vec<String> {
    let is_in_service = |id: &&String| catalogue.get(*id).is_none_or(|brick| !brick.is_disabled);
    default_steps.iter().filter(is_in_service).cloned().collect()
}

/// Why the default workflow would not hold, empty when it does.
pub fn default_workflow_issues(catalogue: &Catalogue, default_steps: &[String]) -> Vec<String> {
    let steps = default_workflow(catalogue, default_steps);
    if steps.is_empty() {
        return vec![tr!("il n'aurait plus aucune brique", "it would have no brick left")];
    }
    workflow_issues(catalogue, &steps, &[])
}

/// What makes a brick a review whose findings call for a correction and another pass: a review
/// by an agent, or the feedback of the merge requests the daemon reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopingReview<'a> {
    /// Severities an agent's review counts; none for the feedback of a merge request, which all counts.
    pub fail_on: &'a [Severity],
    /// Passes before the master is asked; none to go on until nothing is left.
    pub max_passes: Option<u32>,
    /// The bricks that fix the findings, in order, before the next pass.
    pub fixed_by: &'a [String],
    /// The pass is the feedback of the merge requests: it is there to be fixed.
    pub is_watch: bool,
}

pub fn looping_review(brick: &Brick) -> Option<LoopingReview<'_>> {
    if brick.fixed_by.is_empty() || (brick.fail_on.is_none() && brick.watch.is_none()) {
        return None;
    }
    Some(LoopingReview {
        fail_on: brick.fail_on.as_deref().unwrap_or_default(),
        // The passes of a watch are rounds that nothing chains: they limit what starts one.
        max_passes: brick.max_passes.filter(|_| brick.watch.is_none()),
        fixed_by: &brick.fixed_by,
        is_watch: brick.watch.is_some(),
    })
}

/// Passes the loops of a workflow have run, a loop being what the board draws as one
/// (`group_loops` of atlas-desktop/src/workflow.rs, which this must agree with).
pub fn loop_pass_count(steps: &[StepRecord], catalogue: &Catalogue) -> u32 {
    let mut open: Option<&Brick> = None;
    let mut count = 0;
    for (index, step) in steps.iter().enumerate() {
        match open {
            Some(brick) if step.brick_id == brick.id => {}
            Some(brick) if brick.fixed_by.contains(&step.brick_id) => continue,
            _ => {
                let next = steps.get(index + 1).map(|next| &next.brick_id);
                open = catalogue.get(&step.brick_id).filter(|brick| {
                    // A watch always runs again; a review alone merely reports its findings.
                    !brick.fixed_by.is_empty()
                        && (brick.watch.is_some()
                            || next.is_some_and(|next| *next == brick.id || brick.fixed_by.contains(next)))
                });
            }
        }
        if open.is_some() && step.state == StepState::Done {
            count += 1;
        }
    }
    count
}

/// Model of a review pass: the first reads the whole work, the later ones only the fix commits.
pub fn pass_model(brick: &Brick, pass: u32) -> &str {
    match &brick.later_pass_model {
        Some(model) if pass > 1 => model,
        _ => &brick.model,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewOutcome {
    /// Nothing at the threshold: the correction planned after the review, if any, is dropped.
    Converged,
    /// Findings nobody asked to fix: the review was the point, the agent moves on.
    ReportOnly,
    /// Findings to fix, then a fresh pass on the fixes.
    FixAndReview,
    /// Findings left after the last pass: the master decides.
    Exhausted,
}

/// What a finished review pass leads to. `is_fix_expected` is true when the workflow shows the
/// findings must be closed: a correction follows, the pass was born from one, or a later step
/// depends on the review (a ship never leaves with open findings).
pub fn evaluate_review_pass(
    review: LoopingReview<'_>,
    pass: u32,
    findings: u32,
    is_fix_expected: bool,
) -> ReviewOutcome {
    if findings == 0 {
        ReviewOutcome::Converged
    } else if !is_fix_expected && !review.is_watch {
        ReviewOutcome::ReportOnly
    } else if review.max_passes.is_some_and(|max_passes| pass >= max_passes) {
        ReviewOutcome::Exhausted
    } else {
        ReviewOutcome::FixAndReview
    }
}

/// What a later step needs to know of an open session to carry on in it.
#[derive(Debug, Clone, Copy)]
pub struct SessionTraits<'a> {
    pub group: &'a str,
    pub model: &'a str,
    /// None for a session opened without one, which differs from any declared effort.
    pub effort: Option<Effort>,
    /// Read from the environment of the process, which a step carrying on in it cannot change.
    pub cache_ttl: CacheTtl,
    pub skills: &'a [String],
    pub subagent_types: &'a [String],
}

/// Whether the session of one step can carry on with the next: same group, model, effort and prompt
/// cache TTL, and the next brick neither starts from a slash command, nor wants fresh eyes, nor a session of its own, nor
/// skills or subagent types the session was opened without: a session gets them at start.
/// The model and effort are those of the step, which an edit of its brick leaves as they were.
pub fn can_share_session(
    current: SessionTraits<'_>,
    next: &Brick,
    next_model: &str,
    next_effort: Option<Effort>,
) -> bool {
    current.group == next.session
        && current.model == next_model
        && current.effort == next_effort
        && current.cache_ttl == next.effective_cache_ttl()
        && next.command.is_none()
        && next.fail_on.is_none()
        && next.max_passes.is_none()
        && next.watch.is_none()
        && !next.fresh_session
        && next.skills.iter().all(|skill| current.skills.contains(skill))
        && next
            .subagent_types
            .iter()
            .all(|subagent| current.subagent_types.contains(subagent))
}

/// The `{name}` placeholders of a command, each with the byte range it covers.
fn placeholders(template: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    let mut found = Vec::new();
    let mut rest = 0;
    while let Some(open) = template[rest..].find('{').map(|offset| rest + offset) {
        let name_length = template[open + 1..].bytes().take_while(u8::is_ascii_alphabetic).count();
        let close = open + 1 + name_length;
        if name_length > 0 && template[close..].starts_with('}') {
            found.push((open..close + 1, &template[open + 1..close]));
            rest = close + 1;
        } else {
            rest = open + 1;
        }
    }
    found
}

/// Fills the `{name}` placeholders of a brick command; an unknown name is left as it is.
pub fn render_command(template: &str, values: &[(&str, &str)]) -> String {
    let mut rendered = String::new();
    let mut copied = 0;
    for (range, name) in placeholders(template) {
        rendered.push_str(&template[copied..range.start]);
        match values.iter().find(|(key, _)| *key == name) {
            Some((_, value)) => rendered.push_str(value),
            None => rendered.push_str(&template[range.clone()]),
        }
        copied = range.end;
    }
    rendered.push_str(&template[copied..]);
    collapse_whitespace(&rendered)
}

/// Names of the placeholders a command uses.
pub fn command_placeholders(template: &str) -> Vec<&str> {
    placeholders(template).into_iter().map(|(_, name)| name).collect()
}

/// Milliseconds the agent has actively spent in its step: waiting for the master does not count.
pub fn active_step_ms(agent: &AgentRecord, now: DateTime<Utc>) -> i64 {
    let total = crate::clock::parse_iso(&agent.step_started_at).map_or(0, |start| (now - start).num_milliseconds());
    let current_wait = agent.waiting_since.as_deref().map_or(0, |since| elapsed_ms(since, now));
    (total - agent.step_wait_ms - current_wait).max(0)
}

pub fn is_over_threshold(brick: &Brick, agent: &AgentRecord, now: DateTime<Utc>) -> bool {
    active_step_ms(agent, now) > i64::from(brick.threshold_minutes) * MS_PER_MINUTE
}

/// The agent's workflow on one line, its current step in brackets.
pub fn describe_path(agent: &AgentRecord) -> String {
    agent
        .steps
        .iter()
        .filter_map(|step| match step.state {
            StepState::Skipped => None,
            StepState::Current => Some(format!("[{}]", step.name)),
            StepState::Done => Some(format!("{} (done)", step.name)),
            StepState::External => Some(format!("{} (done outside Atlas)", step.name)),
            StepState::Upcoming => Some(step.name.clone()),
        })
        .collect::<Vec<_>>()
        .join(" > ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::tests::shipped_catalogue;
    use crate::fixtures::review_agent;
    use crate::testing::ids;

    /// Steps from their brick ids, done unless said otherwise; the review loops and `mr-watch` watches.
    fn passes(steps: &[(&str, u32, StepState)]) -> u32 {
        let steps: Vec<StepRecord> = steps
            .iter()
            .map(|&(brick_id, pass, state)| StepRecord {
                brick_id: brick_id.to_owned(),
                pass,
                state,
                ..review_agent().steps[0].clone()
            })
            .collect();
        loop_pass_count(&steps, &shipped_catalogue())
    }

    #[test]
    fn counts_the_closed_passes_of_the_loops_and_not_their_fixes() {
        use StepState::{Current, Done, External, Skipped, Upcoming};
        let review = |pass, state| ("review", pass, state);
        let fix = ("correction", 1, Done);
        assert_eq!(passes(&[("plan", 1, Done), review(1, Done), fix, review(2, Done)]), 2);
        // The pass in progress is not closed, nor are the removed and planned ones.
        assert_eq!(passes(&[review(1, Done), fix, review(2, Current)]), 1);
        assert_eq!(
            passes(&[review(1, Done), fix, review(2, Skipped), review(3, Upcoming)]),
            1
        );
        assert_eq!(passes(&[review(1, External), fix]), 0);
        // A recheck the numbered next pass replaced neither counts nor closes the loop.
        assert_eq!(
            passes(&[review(1, Done), fix, review(2, Done), review(2, Skipped), fix]),
            2
        );
        // Two loops of one workflow add up.
        let watch = ("mr-watch", 1, Done);
        assert_eq!(passes(&[review(1, Done), fix, ("ship", 1, Done), watch]), 2);
    }

    #[test]
    fn counts_no_pass_for_a_review_that_only_reports_or_a_brick_that_left_the_catalogue() {
        use StepState::Done;
        assert_eq!(passes(&[("review", 1, Done)]), 0);
        assert_eq!(passes(&[("review", 1, Done), ("ship", 1, Done)]), 0);
        // A watch loops from its first pass.
        assert_eq!(passes(&[("mr-watch", 1, Done)]), 1);
        assert_eq!(
            passes(&[("ghost", 1, Done), ("correction", 1, Done), ("ghost", 2, Done)]),
            0
        );
    }

    #[test]
    fn accepts_the_default_workflow_and_names_what_breaks_another() {
        let catalogue = shipped_catalogue();
        let default_steps = ids(&["implementation", "review", "correction", "ship"]);
        assert!(workflow_issues(&catalogue, &default_steps, &[]).is_empty());
        let issues = workflow_issues(&catalogue, &ids(&["correction", "ghost"]), &[]);
        assert_eq!(
            issues[0],
            format!(
                "correction doit venir après {}",
                catalogue["correction"].requires.join(" ou ")
            )
        );
        assert!(issues[1].starts_with("brique inconnue : ghost. Briques du catalogue : address-threads, correction, "));
    }

    #[test]
    fn ships_after_a_review_or_the_handling_of_the_feedback() {
        let catalogue = shipped_catalogue();
        for steps in [["address-threads", "ship", "mr-watch"], ["review", "ship", "mr-watch"]] {
            assert!(workflow_issues(&catalogue, &ids(&steps), &[]).is_empty(), "{steps:?}");
        }
        for steps in [["implementation", "ship"], ["ship", "address-threads"]] {
            assert_eq!(
                workflow_issues(&catalogue, &ids(&steps), &ids(&["qualification"])),
                ["ship doit venir après review ou address-threads"],
                "{steps:?}"
            );
        }
    }

    #[test]
    fn counts_the_bricks_already_done_for_the_dependencies() {
        let catalogue = shipped_catalogue();
        assert!(workflow_issues(&catalogue, &ids(&["correction"]), &catalogue["correction"].requires).is_empty());
    }

    #[test]
    fn offers_a_disabled_brick_to_no_workflow() {
        let mut catalogue = shipped_catalogue();
        catalogue["rapport"].is_disabled = true;
        assert_eq!(
            workflow_issues(&catalogue, &ids(&["rapport"]), &[]),
            ["brique désactivée : rapport"]
        );
    }

    #[test]
    fn decides_what_follows_a_review_pass() {
        let catalogue = shipped_catalogue();
        let review = looping_review(&catalogue["review"]).expect("looping review");
        assert_eq!(evaluate_review_pass(review, 1, 0, true), ReviewOutcome::Converged);
        assert_eq!(evaluate_review_pass(review, 1, 2, false), ReviewOutcome::ReportOnly);
        // The shipped review has no limit: it goes on until nothing is left.
        for pass in [1, 3, 12] {
            assert_eq!(evaluate_review_pass(review, pass, 2, true), ReviewOutcome::FixAndReview);
        }
        let limited = LoopingReview {
            max_passes: Some(2),
            ..review
        };
        assert_eq!(evaluate_review_pass(limited, 1, 2, true), ReviewOutcome::FixAndReview);
        assert_eq!(evaluate_review_pass(limited, 2, 2, true), ReviewOutcome::Exhausted);
        assert!(looping_review(&catalogue["plan"]).is_none());
    }

    #[test]
    fn reads_later_passes_with_the_lighter_model() {
        let catalogue = shipped_catalogue();
        assert_eq!(pass_model(&catalogue["review"], 1), "opus");
        assert_eq!(pass_model(&catalogue["review"], 2), "sonnet");
        assert_eq!(pass_model(&catalogue["plan"], 2), catalogue["plan"].model);
    }

    #[test]
    fn shares_a_session_only_within_a_group_and_model() {
        let catalogue = shipped_catalogue();
        let tests = &catalogue["tests"];
        let session = SessionTraits {
            group: &tests.session,
            model: &tests.model,
            effort: tests.effort,
            cache_ttl: tests.effective_cache_ttl(),
            skills: &[],
            subagent_types: &[],
        };
        assert_eq!(
            can_share_session(session, tests, &tests.model, tests.effort),
            !tests.fresh_session
        );
        assert!(!can_share_session(
            SessionTraits {
                model: "other",
                ..session
            },
            tests,
            &tests.model,
            tests.effort
        ));
        // Subagents are no tool permission: a session opened without them carries on into a brick that uses them.
        let mut subagent_user = tests.clone();
        subagent_user.subagents = true;
        assert!(can_share_session(session, &subagent_user, &tests.model, tests.effort));
        // A review starts from a slash command and loops: always a session of its own.
        let review = &catalogue["review"];
        assert!(!can_share_session(
            SessionTraits {
                group: &review.session,
                model: &review.model,
                ..session
            },
            review,
            &review.model,
            review.effort
        ));
        // A brick that needs a skill the session was opened without starts again with it.
        let mut skilled = tests.clone();
        skilled.skills = vec!["deep-review".to_owned()];
        assert!(!can_share_session(session, &skilled, &tests.model, skilled.effort));
        let skills = ["deep-review".to_owned(), "other".to_owned()];
        assert!(can_share_session(
            SessionTraits {
                skills: &skills,
                ..session
            },
            &skilled,
            &tests.model,
            skilled.effort
        ));
    }

    #[test]
    fn shares_a_session_only_between_bricks_of_the_same_effort() {
        let mut next = shipped_catalogue()["tests"].clone();
        (next.fresh_session, next.subagents) = (false, false);
        next.skills.clear();
        let cases = [
            (None, None, true),
            (Some(Effort::High), Some(Effort::High), true),
            (Some(Effort::High), Some(Effort::Low), false),
            (Some(Effort::High), None, false),
            (None, Some(Effort::High), false),
        ];
        for (current, wanted, is_shared) in cases {
            let session = SessionTraits {
                group: &next.session,
                model: &next.model,
                effort: current,
                cache_ttl: next.effective_cache_ttl(),
                skills: &[],
                subagent_types: &[],
            };
            assert_eq!(
                can_share_session(session, &next, &next.model, wanted),
                is_shared,
                "{current:?} then {wanted:?}"
            );
        }
    }

    #[test]
    fn shares_a_session_only_between_steps_of_the_same_effective_cache_ttl() {
        let mut next = shipped_catalogue()["tests"].clone();
        (next.fresh_session, next.subagents) = (false, false);
        next.skills.clear();
        let (short, long) = (CacheTtl::FiveMinutes, CacheTtl::OneHour);
        let cases = [
            (short, Some(short), true),
            (long, Some(long), true),
            // A brick without the field runs with one hour.
            (long, None, true),
            (short, None, false),
            (short, Some(long), false),
            (long, Some(short), false),
        ];
        for (current, wanted, is_shared) in cases {
            next.cache_ttl = wanted;
            let session = SessionTraits {
                group: &next.session,
                model: &next.model,
                effort: next.effort,
                cache_ttl: current,
                skills: &[],
                subagent_types: &[],
            };
            assert_eq!(
                can_share_session(session, &next, &next.model, next.effort),
                is_shared,
                "{current:?} then {wanted:?}"
            );
        }
    }

    #[test]
    fn fills_the_placeholders_of_a_command_and_leaves_unknown_ones() {
        let template = "/review {range}\n  du dépôt {worktree}. {unknown} {} {a1}";
        assert_eq!(
            render_command(template, &[("range", "la branche x"), ("worktree", "/wt")]),
            "/review la branche x du dépôt /wt. {unknown} {} {a1}"
        );
        assert_eq!(command_placeholders(template), ["range", "worktree", "unknown"]);
    }
}
