// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The workflow of an agent as a row draws it: its steps, with each run of passes and fixes gathered in one loop.

use crate::model::{AgentStatus, AgentStepView, AgentView, BrickSummary, StepState, StepUsage};

/// One turn of a loop: the pass of its brick, then the steps that fix what it found.
#[derive(Debug, Clone)]
pub struct LoopIteration<'a> {
    pub pass: &'a AgentStepView,
    pub fixes: Vec<&'a AgentStepView>,
}

#[derive(Debug, Clone)]
pub struct WorkflowLoop<'a> {
    /// The brick that owns the loop: the review, or the watch of the merge requests.
    pub brick: &'a BrickSummary,
    /// Never empty.
    pub iterations: Vec<LoopIteration<'a>>,
}

#[derive(Debug, Clone)]
pub enum RowItem<'a> {
    Step(&'a AgentStepView),
    Loop(WorkflowLoop<'a>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IterationState {
    Done,
    Current,
    Upcoming,
    Skipped,
}

pub fn current_step(agent: &AgentView) -> Option<&AgentStepView> {
    agent.steps.iter().find(|step| step.state == StepState::Current)
}

/// Time elapsed on the current wait or step, none once the agent is done.
pub fn elapsed_label(agent: &AgentView, now: chrono::DateTime<chrono::Utc>) -> Option<String> {
    let since = match agent.status {
        AgentStatus::Done => return None,
        AgentStatus::Waiting => agent.waiting_since.as_ref().unwrap_or(&agent.step_started_at),
        AgentStatus::Working | AgentStatus::Blocked => &agent.step_started_at,
    };
    Some(crate::format::elapsed(since, now))
}

/// A watch always runs again on what it finds. A review does only with a fix or another pass right
/// after it: alone, it merely reports its findings (`ReportOnly` of the daemon, `workflow.rs`).
fn can_run_again(brick: &BrickSummary, next: Option<&AgentStepView>) -> bool {
    brick.is_watch || next.is_some_and(|next| next.brick_id == brick.id || brick.fixed_by.contains(&next.brick_id))
}

/// The steps of a workflow with each run of passes and fixes gathered in one loop. A step whose
/// brick left the catalogue, or no longer says what fixes it, stays an ordinary step.
pub fn group_loops<'a>(steps: &'a [AgentStepView], bricks: &'a [BrickSummary]) -> Vec<RowItem<'a>> {
    let mut items: Vec<RowItem<'a>> = Vec::new();
    for (index, step) in steps.iter().enumerate() {
        // Only the last item can still be open: an ordinary step closes the loop before it.
        if let Some(RowItem::Loop(open)) = items.last_mut() {
            if step.brick_id == open.brick.id {
                // A planned recheck the daemon replaced carries the number of the pass that took its
                // place: it is no pass of its own, and a fix planned after it belongs to that one.
                let is_replaced = step.state == StepState::Skipped
                    && open
                        .iterations
                        .last()
                        .is_some_and(|iteration| iteration.pass.pass == step.pass);
                if !is_replaced {
                    open.iterations.push(LoopIteration {
                        pass: step,
                        fixes: Vec::new(),
                    });
                }
                continue;
            }
            if open.brick.fixed_by.contains(&step.brick_id) {
                if let Some(iteration) = open.iterations.last_mut() {
                    iteration.fixes.push(step);
                }
                continue;
            }
        }
        let looping = bricks.iter().find(|brick| {
            brick.id == step.brick_id
                && brick.max_passes.is_some()
                && !brick.fixed_by.is_empty()
                && can_run_again(brick, steps.get(index + 1))
        });
        items.push(match looping {
            Some(brick) => RowItem::Loop(WorkflowLoop {
                brick,
                iterations: vec![LoopIteration {
                    pass: step,
                    fixes: Vec::new(),
                }],
            }),
            None => RowItem::Step(step),
        });
    }
    items
}

impl LoopIteration<'_> {
    /// An iteration is in progress as long as the agent is on any of its steps, the fixes included.
    pub fn state(&self) -> IterationState {
        if self.pass.state == StepState::Current || self.fixes.iter().any(|fix| fix.state == StepState::Current) {
            return IterationState::Current;
        }
        match self.pass.state {
            StepState::Upcoming => IterationState::Upcoming,
            StepState::Current => IterationState::Current,
            StepState::Done | StepState::External => IterationState::Done,
            StepState::Skipped => IterationState::Skipped,
        }
    }
}

impl WorkflowLoop<'_> {
    /// Board columns the loop takes: those of one iteration, however many passes it runs.
    pub fn column_count(&self) -> usize {
        1 + self.brick.fixed_by.len()
    }

    /// The iteration the loop stands at: the one in progress, else the last that ran. A converged
    /// loop ends on removed passes and one not reached yet only plans them: neither says where it stands.
    pub fn active_index(&self) -> usize {
        let state_at = |wanted| move |iteration: &LoopIteration<'_>| iteration.state() == wanted;
        self.iterations
            .iter()
            .position(state_at(IterationState::Current))
            .or_else(|| self.iterations.iter().rposition(state_at(IterationState::Done)))
            .unwrap_or_default()
    }

    /// The cells of an iteration, one per column of the loop. A pass that found nothing to fix plans
    /// no fix: its column shows the fix crossed out once the pass is over, still to come before.
    pub fn cells(&self, index: usize) -> Vec<AgentStepView> {
        let iteration = &self.iterations[index];
        let state = match iteration.state() {
            IterationState::Done | IterationState::Skipped => StepState::Skipped,
            IterationState::Current if iteration.pass.state == StepState::Skipped => StepState::Skipped,
            IterationState::Current | IterationState::Upcoming => StepState::Upcoming,
        };
        let missing = self
            .brick
            .fixed_by
            .iter()
            .filter(|brick_id| !iteration.fixes.iter().any(|fix| fix.brick_id == **brick_id))
            .map(|brick_id| {
                let ran = self
                    .iterations
                    .iter()
                    .flat_map(|other| &other.fixes)
                    .find(|fix| fix.brick_id == *brick_id);
                AgentStepView {
                    id: format!("{}:{brick_id}", iteration.pass.id),
                    brick_id: brick_id.clone(),
                    name: ran.map_or_else(|| brick_id.clone(), |fix| fix.name.clone()),
                    state,
                    started_at: None,
                    ended_at: None,
                    wait_ms: 0,
                    usage: None,
                    tool_calls: None,
                    findings: None,
                    delivered: Vec::new(),
                    ..iteration.pass.clone()
                }
            });
        std::iter::once(iteration.pass)
            .chain(iteration.fixes.iter().copied())
            .cloned()
            .chain(missing)
            .collect()
    }
}

/// How `feedback` of the daemon (`service/merge_requests.rs`) heads what a watch pass found.
const PIPELINE_FAILED_MARKER: &str = "Pipeline failed.";
const THREADS_MARKER: &str = "Threads waiting for an answer:";

/// Why a loop ran one more pass.
#[derive(Debug, PartialEq, Eq)]
pub enum PassReason {
    Findings(Option<u32>),
    Feedback {
        is_pipeline_failed: bool,
        has_threads: bool,
        count: Option<u32>,
    },
}

/// Read from the iteration before: what its pass reported.
pub fn pass_reason(previous: &LoopIteration<'_>, brick: &BrickSummary) -> PassReason {
    let count = previous.pass.findings;
    if !brick.is_watch {
        return PassReason::Findings(count);
    }
    // Whole lines only: an excerpt of a thread is quoted, so it cannot pass for a heading.
    let feedback = previous
        .pass
        .delivered
        .iter()
        .find(|field| field.name == "feedback")
        .map_or("", |field| &field.text);
    PassReason::Feedback {
        is_pipeline_failed: feedback.lines().any(|line| line.starts_with(PIPELINE_FAILED_MARKER)),
        has_threads: feedback.lines().any(|line| line == THREADS_MARKER),
        count,
    }
}

/// Milliseconds the agent actually worked on a step, its wait for the master excluded; none while it has not ended.
pub fn active_ms(step: &AgentStepView) -> Option<i64> {
    let at = |date: &Option<String>| crate::format::parse_date(date.as_deref()?);
    let span = at(&step.ended_at)? - at(&step.started_at)?;
    Some((span.num_milliseconds() - step.wait_ms).max(0))
}

/// What a step cost, in input-token equivalents, from the public API price ratios. A session
/// re-reads its whole conversation from the cache on every turn: adding those reads up at face
/// value makes a small step look huge, while they are billed a tenth of a fresh token.
pub fn weighted_tokens(usage: &StepUsage) -> u64 {
    let weighted = usage.input_tokens as f64
        + usage.output_tokens as f64 * 5.0
        + usage.cache_write_tokens as f64 * 1.25
        + usage.cache_read_tokens as f64 * 0.1;
    weighted.round() as u64
}

#[cfg(test)]
pub mod tests {
    use serde_json::json;

    use super::*;

    pub fn step(id: &str, brick: &str, state: &str, pass: u32) -> AgentStepView {
        serde_json::from_value(
            json!({ "id": id, "brickId": brick, "name": brick, "state": state, "pass": pass,
            "model": "sonnet", "effort": null, "startedAt": null, "endedAt": null, "waitMs": 0, "usage": null,
            "toolCalls": null, "findings": null, "delivered": [] }),
        )
        .expect("a step")
    }

    pub fn brick(id: &str, fixed_by: &[&str], is_watch: bool) -> BrickSummary {
        serde_json::from_value(
            json!({ "id": id, "name": id, "description": "", "effort": null, "cacheTtl": null,
            "isDisabled": false, "isWatch": is_watch, "maxPasses": if fixed_by.is_empty() { None } else { Some(3) },
            "fixedBy": fixed_by }),
        )
        .expect("a brick")
    }

    fn the_loop<'a>(items: &'a [RowItem<'a>]) -> &'a WorkflowLoop<'a> {
        items
            .iter()
            .find_map(|item| match item {
                RowItem::Loop(found) => Some(found),
                RowItem::Step(_) => None,
            })
            .expect("a loop")
    }

    #[test]
    fn gathers_passes_and_fixes_and_closes_on_another_step() {
        let bricks = [brick("review", &["fix"], false), brick("code", &[], false)];
        let steps = [
            step("1", "code", "done", 1),
            step("2", "review", "done", 1),
            step("3", "fix", "done", 1),
            step("4", "review", "current", 2),
            step("5", "ship", "upcoming", 1),
        ];
        let items = group_loops(&steps, &bricks);
        assert_eq!(items.len(), 3);
        let found = the_loop(&items);
        assert_eq!(
            (found.iterations.len(), found.active_index(), found.column_count()),
            (2, 1, 2)
        );
        assert!(matches!(items[2], RowItem::Step(last) if last.id == "5"));
    }

    #[test]
    fn a_review_alone_is_no_loop_but_a_watch_alone_is() {
        let bricks = [brick("review", &["fix"], false), brick("watch", &["answer"], true)];
        let steps = [step("1", "review", "done", 1), step("2", "watch", "current", 1)];
        let items = group_loops(&steps, &bricks);
        assert!(matches!(items[0], RowItem::Step(_)));
        assert!(matches!(items[1], RowItem::Loop(_)));
    }

    #[test]
    fn a_replaced_recheck_is_no_pass_and_gives_its_fix_to_the_pass_before() {
        let bricks = [brick("review", &["fix"], false)];
        let steps = [
            step("1", "review", "done", 1),
            step("2", "review", "skipped", 1),
            step("3", "fix", "current", 1),
        ];
        let items = group_loops(&steps, &bricks);
        let found = the_loop(&items);
        assert_eq!(found.iterations.len(), 1);
        assert_eq!(found.iterations[0].fixes[0].id, "3");
    }

    #[test]
    fn a_pass_without_fix_shows_it_crossed_out_once_over_and_to_come_before() {
        let bricks = [brick("review", &["fix"], false)];
        let steps = [step("1", "review", "done", 1), step("2", "review", "current", 2)];
        let items = group_loops(&steps, &bricks);
        let found = the_loop(&items);
        let states = |index| found.cells(index).iter().map(|cell| cell.state).collect::<Vec<_>>();
        assert_eq!(states(0), [StepState::Done, StepState::Skipped]);
        assert_eq!(states(1), [StepState::Current, StepState::Upcoming]);
    }

    #[test]
    fn a_converged_loop_stands_at_the_last_pass_that_ran() {
        let bricks = [brick("review", &["fix"], false)];
        let steps = [
            step("1", "review", "done", 1),
            step("2", "fix", "done", 1),
            step("3", "review", "done", 2),
            step("4", "review", "skipped", 3),
        ];
        assert_eq!(the_loop(&group_loops(&steps, &bricks)).active_index(), 1);
    }

    #[test]
    fn a_quoted_heading_is_not_a_reason_to_run_again() {
        let watch = brick("watch", &["answer"], true);
        let mut pass = step("1", "watch", "done", 1);
        pass.delivered = vec![crate::model::StepField {
            name: "feedback".to_owned(),
            text: "Pipeline failed. See the job\n> Threads waiting for an answer:".to_owned(),
        }];
        let iteration = LoopIteration {
            pass: &pass,
            fixes: Vec::new(),
        };
        assert_eq!(
            pass_reason(&iteration, &watch),
            PassReason::Feedback {
                is_pipeline_failed: true,
                has_threads: false,
                count: None
            }
        );
    }

    #[test]
    fn the_wait_for_the_master_is_not_active_time() {
        let mut ended = step("1", "code", "done", 1);
        ended.started_at = Some("2026-01-01T10:00:00Z".to_owned());
        assert_eq!(active_ms(&ended), None);
        ended.ended_at = Some("2026-01-01T10:10:00Z".to_owned());
        ended.wait_ms = 240_000;
        assert_eq!(active_ms(&ended), Some(360_000));
    }

    #[test]
    fn cache_reads_weigh_a_tenth_of_a_fresh_token() {
        let usage = StepUsage {
            input_tokens: 100,
            output_tokens: 10,
            cache_read_tokens: 1000,
            cache_write_tokens: 40,
        };
        assert_eq!(weighted_tokens(&usage), 300);
    }
}
