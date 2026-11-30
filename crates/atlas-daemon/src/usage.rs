// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the factory consumed, over a period or in one workflow, added up from the registry.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Days, NaiveTime, TimeDelta, TimeZone, Utc};

use crate::catalogue::Catalogue;
use crate::clock::{iso, parse_iso};
use crate::contract::{
    StepState, StepUsage, UsageAgent, UsageLine, UsageOrchestrator, UsageReport, UsageTotals, WorkflowSummary,
};
use crate::store::{StepRecord, UsageRun, UsageStep};
use crate::workflow::loop_pass_count;

const TOP_AGENT_LIMIT: usize = 10;

/// The ISO date a period of `days` calendar days of `zone`, today included, starts at.
pub fn period_start<Zone: TimeZone>(days: u32, now: DateTime<Utc>, zone: &Zone) -> String {
    let today = now.with_timezone(zone).date_naive();
    let first_day = today - Days::new(u64::from(days.saturating_sub(1)));
    let midnight = first_day.and_time(NaiveTime::MIN);
    // Some zones skip midnight when their clocks move forward: the day then starts an hour later.
    let start = zone
        .from_local_datetime(&midnight)
        .earliest()
        .or_else(|| zone.from_local_datetime(&(midnight + TimeDelta::hours(1))).earliest())
        .map_or_else(|| midnight.and_utc(), |start| start.with_timezone(&Utc));
    iso(start)
}

fn token_count(usage: StepUsage) -> u64 {
    usage.input_tokens + usage.output_tokens + usage.cache_read_tokens + usage.cache_write_tokens
}

/// Milliseconds a step worked, the wait for the master excluded; none when its dates are unreadable.
fn active_ms(started_at: Option<&str>, ended_at: &str, wait_ms: i64) -> Option<u64> {
    let (start, end) = started_at.and_then(parse_iso).zip(parse_iso(ended_at))?;
    Some(u64::try_from((end - start).num_milliseconds() - wait_ms).unwrap_or(0))
}

/// The whole of one workflow. Only a closed step has its measures: the current one is not counted.
pub fn workflow_summary(steps: &[StepRecord], catalogue: &Catalogue) -> WorkflowSummary {
    let mut summary = WorkflowSummary {
        loop_pass_count: loop_pass_count(steps, catalogue),
        ..WorkflowSummary::default()
    };
    for step in steps {
        if step.state != StepState::Skipped {
            summary.step_count += 1;
        }
        if matches!(step.state, StepState::Done | StepState::External) {
            summary.done_step_count += 1;
        }
        if step.state != StepState::Done {
            continue;
        }
        if let Some(usage) = step.usage {
            *summary.tokens.get_or_insert_default() += usage;
        }
        if let Some(tool_calls) = step.tool_calls {
            *summary.tool_calls.get_or_insert_default() += u64::from(tool_calls);
        }
        let ended_at = step.ended_at.as_deref().unwrap_or_default();
        if let Some(active) = active_ms(step.started_at.as_deref(), ended_at, step.wait_ms) {
            *summary.active_ms.get_or_insert_default() += active;
            *summary.wait_ms.get_or_insert_default() += u64::try_from(step.wait_ms).unwrap_or(0);
        }
    }
    summary
}

/// The sums of one line of the report, or of the whole of it.
#[derive(Default)]
struct Sum<'a> {
    label: String,
    tokens: StepUsage,
    active_ms: u64,
    wait_ms: u64,
    agent_ids: BTreeSet<&'a str>,
}

impl<'a> Sum<'a> {
    fn add_step(&mut self, step: &'a UsageStep) {
        self.tokens += step.usage.unwrap_or_default();
        self.active_ms += active_ms(step.started_at.as_deref(), &step.ended_at, step.wait_ms).unwrap_or(0);
        self.wait_ms += u64::try_from(step.wait_ms).unwrap_or(0);
        self.agent_ids.insert(&step.agent_id);
    }

    fn totals(&self) -> UsageTotals {
        UsageTotals {
            tokens: self.tokens,
            active_ms: self.active_ms,
            wait_ms: self.wait_ms,
            agent_count: self.agent_ids.len() as u64,
        }
    }
}

/// Lines by key; each takes the label it was last asked under.
#[derive(Default)]
struct Breakdown<'a>(BTreeMap<String, Sum<'a>>);

impl<'a> Breakdown<'a> {
    fn line(&mut self, key: &str, label: &str) -> &mut Sum<'a> {
        let sum = self.0.entry(key.to_owned()).or_default();
        label.clone_into(&mut sum.label);
        sum
    }

    /// The lines in the order of their keys.
    fn by_key(self) -> Vec<UsageLine> {
        self.0
            .into_iter()
            .map(|(key, sum)| UsageLine {
                totals: sum.totals(),
                label: sum.label,
                key,
            })
            .collect()
    }

    /// The lines that consumed the most tokens first.
    fn by_tokens(self) -> Vec<UsageLine> {
        let mut lines = self.by_key();
        lines.sort_by_key(|line| std::cmp::Reverse(token_count(line.totals.tokens)));
        lines
    }
}

/// Adds up the closed `steps` and the orchestrator's `runs` of a period, both oldest first. The
/// days are those of `zone`. The orchestrator has no project, brick or agent: it only counts in the
/// totals, the days and the models.
pub fn build_report<Zone: TimeZone>(
    since: Option<String>,
    steps: &[UsageStep],
    runs: &[UsageRun],
    zone: &Zone,
) -> UsageReport {
    let day_of = |date: &str| parse_iso(date).map(|date| date.with_timezone(zone).date_naive().to_string());
    let mut totals = Sum::default();
    let mut days = Breakdown::default();
    let mut models = Breakdown::default();
    let mut projects = Breakdown::default();
    let mut bricks = Breakdown::default();
    let mut agents: BTreeMap<&str, (&UsageStep, Sum<'_>)> = BTreeMap::new();
    for step in steps {
        totals.add_step(step);
        if let Some(day) = day_of(&step.ended_at) {
            days.line(&day, &day).add_step(step);
        }
        models.line(&step.model, &step.model).add_step(step);
        projects.line(&step.repo_path, &step.repo_name).add_step(step);
        bricks.line(&step.brick_id, &step.name).add_step(step);
        let (_, sum) = agents.entry(&step.agent_id).or_insert_with(|| (step, Sum::default()));
        sum.add_step(step);
    }

    let mut orchestrator = UsageOrchestrator::default();
    for run in runs {
        orchestrator.run_count += 1;
        orchestrator.duration_ms += run.duration_ms;
        orchestrator.tokens += run.usage;
        totals.tokens += run.usage;
        if let Some(day) = day_of(&run.created_at) {
            days.line(&day, &day).tokens += run.usage;
        }
        models.line(&run.model, &run.model).tokens += run.usage;
    }

    let mut top_agents: Vec<UsageAgent> = agents
        .into_values()
        .map(|(step, sum)| UsageAgent {
            id: step.agent_id.clone(),
            ticket_ref: step.ticket_ref.clone(),
            title: step.title.clone(),
            repo_name: step.repo_name.clone(),
            is_archived: step.is_archived,
            tokens: sum.tokens,
            active_ms: sum.active_ms,
            wait_ms: sum.wait_ms,
        })
        .collect();
    top_agents.sort_by_key(|agent| std::cmp::Reverse(token_count(agent.tokens)));
    top_agents.truncate(TOP_AGENT_LIMIT);

    UsageReport {
        since,
        totals: totals.totals(),
        days: days.by_key(),
        models: models.by_tokens(),
        projects: projects.by_tokens(),
        bricks: bricks.by_tokens(),
        top_agents,
        orchestrator,
        steps_without_usage: steps.iter().filter(|step| step.usage.is_none()).count() as u64,
    }
}

#[cfg(test)]
mod tests;
