// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The sums of the usage report, on records written by hand and in a fixed time zone.

use chrono::FixedOffset;

use super::*;
use crate::catalogue::tests::shipped_catalogue;

fn tokens(count: u64) -> StepUsage {
    StepUsage {
        input_tokens: count,
        output_tokens: count * 2,
        cache_read_tokens: count * 3,
        cache_write_tokens: count * 4,
    }
}

/// A step of ten minutes, two of them spent waiting.
fn step(agent_id: &str, brick_id: &str, count: u64) -> UsageStep {
    UsageStep {
        agent_id: agent_id.to_owned(),
        ticket_ref: format!("SHOP-{agent_id}"),
        title: format!("Work {agent_id}"),
        repo_path: "/repos/shop".to_owned(),
        repo_name: "shop".to_owned(),
        is_archived: false,
        brick_id: brick_id.to_owned(),
        name: brick_id.to_uppercase(),
        model: "sonnet".to_owned(),
        started_at: Some("2026-01-01T10:00:00.000Z".to_owned()),
        ended_at: "2026-01-01T10:10:00.000Z".to_owned(),
        wait_ms: 120_000,
        usage: Some(tokens(count)),
    }
}

fn run(model: &str, count: u64) -> UsageRun {
    UsageRun {
        model: model.to_owned(),
        usage: tokens(count),
        duration_ms: 5_000,
        created_at: "2026-01-02T08:00:00.000Z".to_owned(),
    }
}

fn utc_report(steps: &[UsageStep], runs: &[UsageRun]) -> UsageReport {
    build_report(None, steps, runs, &Utc)
}

fn summary(lines: &[UsageLine]) -> Vec<(&str, &str, u64, u64)> {
    lines
        .iter()
        .map(|line| {
            (
                line.key.as_str(),
                line.label.as_str(),
                line.totals.tokens.input_tokens,
                line.totals.agent_count,
            )
        })
        .collect()
}

#[test]
fn starts_a_period_at_the_midnight_of_the_zone_with_today_counted() {
    let now = parse_iso("2026-03-10T23:30:00.000Z").expect("date");
    assert_eq!(period_start(7, now, &Utc), "2026-03-04T00:00:00.000Z");
    // Two hours east it is already the 11th.
    let east = FixedOffset::east_opt(2 * 3600).expect("zone");
    assert_eq!(period_start(7, now, &east), "2026-03-04T22:00:00.000Z");
    assert_eq!(period_start(1, now, &east), "2026-03-10T22:00:00.000Z");
}

#[test]
fn adds_up_each_kind_of_token_the_times_and_the_distinct_agents() {
    let report = utc_report(
        &[step("a", "plan", 1), step("a", "ship", 10), step("b", "plan", 100)],
        &[],
    );
    assert_eq!(
        report.totals,
        UsageTotals {
            tokens: tokens(111),
            active_ms: 3 * 480_000,
            wait_ms: 3 * 120_000,
            agent_count: 2,
        }
    );
}

#[test]
fn never_counts_a_negative_active_time() {
    let waited_longer = UsageStep {
        wait_ms: 3_600_000,
        ..step("a", "plan", 1)
    };
    let never_started = UsageStep {
        started_at: None,
        wait_ms: 0,
        ..step("a", "ship", 1)
    };
    let report = utc_report(&[waited_longer, never_started], &[]);
    assert_eq!((report.totals.active_ms, report.totals.wait_ms), (0, 3_600_000));
}

#[test]
fn breaks_the_period_down_by_day_of_the_zone_model_project_and_brick() {
    let other = UsageStep {
        repo_path: "/repos/api".to_owned(),
        repo_name: "api".to_owned(),
        model: "opus".to_owned(),
        ended_at: "2026-01-01T23:30:00.000Z".to_owned(),
        ..step("b", "plan", 100)
    };
    let steps = [step("a", "plan", 1), step("a", "ship", 10), other];
    let report = utc_report(&steps, &[]);
    assert_eq!(summary(&report.days), [("2026-01-01", "2026-01-01", 111, 2)]);
    assert_eq!(
        summary(&report.models),
        [("opus", "opus", 100, 1), ("sonnet", "sonnet", 11, 1)]
    );
    assert_eq!(
        summary(&report.projects),
        [("/repos/api", "api", 100, 1), ("/repos/shop", "shop", 11, 1)]
    );
    assert_eq!(
        summary(&report.bricks),
        [("plan", "PLAN", 101, 2), ("ship", "SHIP", 10, 1)]
    );
    let east = FixedOffset::east_opt(3600).expect("zone");
    let shifted = build_report(None, &steps, &[], &east);
    assert_eq!(
        summary(&shifted.days),
        [
            ("2026-01-01", "2026-01-01", 11, 1),
            ("2026-01-02", "2026-01-02", 100, 1)
        ]
    );
}

#[test]
fn lists_the_ten_agents_that_consumed_the_most_tokens_archived_ones_included() {
    let mut steps: Vec<UsageStep> = (1..=12)
        .map(|index| step(&format!("{index:02}"), "plan", index))
        .collect();
    steps[11].is_archived = true;
    // Many cache reads and nothing else still rank by their plain count.
    steps[0].usage = Some(StepUsage {
        cache_read_tokens: 1_000,
        ..StepUsage::default()
    });
    let report = utc_report(&steps, &[]);
    let ids: Vec<&str> = report.top_agents.iter().map(|agent| agent.id.as_str()).collect();
    assert_eq!(ids, ["01", "12", "11", "10", "09", "08", "07", "06", "05", "04"]);
    assert!(report.top_agents[1].is_archived);
    assert_eq!(
        (report.top_agents[1].active_ms, report.top_agents[1].wait_ms),
        (480_000, 120_000)
    );
}

#[test]
fn counts_the_orchestrator_apart_and_in_the_totals_days_and_models_only() {
    let report = utc_report(&[step("a", "plan", 1)], &[run("haiku", 10), run("sonnet", 100)]);
    assert_eq!(
        report.orchestrator,
        UsageOrchestrator {
            tokens: tokens(110),
            run_count: 2,
            duration_ms: 10_000,
        }
    );
    assert_eq!((report.totals.tokens, report.totals.agent_count), (tokens(111), 1));
    assert_eq!(report.totals.active_ms, 480_000);
    assert_eq!(
        summary(&report.days),
        [("2026-01-01", "2026-01-01", 1, 1), ("2026-01-02", "2026-01-02", 110, 0)]
    );
    assert_eq!(
        summary(&report.models),
        [("sonnet", "sonnet", 101, 1), ("haiku", "haiku", 10, 0)]
    );
    assert_eq!(summary(&report.projects), [("/repos/shop", "shop", 1, 1)]);
    assert_eq!(summary(&report.bricks), [("plan", "PLAN", 1, 1)]);
    assert_eq!(report.top_agents.len(), 1);
    assert_eq!(report.top_agents[0].tokens, tokens(1));
}

#[test]
fn counts_the_time_of_a_step_without_usage_and_says_how_many_there_are() {
    let unread = UsageStep {
        usage: None,
        ..step("a", "plan", 0)
    };
    let report = utc_report(&[unread, step("a", "ship", 1)], &[]);
    assert_eq!(report.steps_without_usage, 1);
    assert_eq!((report.totals.tokens, report.totals.active_ms), (tokens(1), 960_000));
}

#[test]
fn reports_nothing_for_an_empty_registry() {
    assert_eq!(utc_report(&[], &[]), UsageReport::default());
}

/// A closed step of an agent, ten minutes long with two of them spent waiting.
fn record(brick_id: &str, state: StepState) -> StepRecord {
    StepRecord {
        id: brick_id.to_owned(),
        brick_id: brick_id.to_owned(),
        name: brick_id.to_owned(),
        state,
        pass: 1,
        model: "sonnet".to_owned(),
        effort: None,
        started_at: Some("2026-01-01T10:00:00.000Z".to_owned()),
        ended_at: Some("2026-01-01T10:10:00.000Z".to_owned()),
        wait_ms: 120_000,
        usage: Some(tokens(1)),
        tool_calls: Some(5),
        output: None,
        session_id: None,
        head_sha: None,
        findings: None,
        submitted_at: None,
        submissions: 0,
    }
}

#[test]
fn sums_up_the_closed_steps_of_a_workflow_only() {
    // The current, skipped and upcoming ones carry measures to show none of them is read.
    let steps = [
        record("plan", StepState::Done),
        record("implementation", StepState::Done),
        record("tests", StepState::External),
        record("review", StepState::Current),
        record("correction", StepState::Skipped),
        record("ship", StepState::Upcoming),
    ];
    assert_eq!(
        workflow_summary(&steps, &shipped_catalogue()),
        WorkflowSummary {
            tokens: Some(tokens(2)),
            active_ms: Some(960_000),
            wait_ms: Some(240_000),
            tool_calls: Some(10),
            done_step_count: 3,
            step_count: 5,
            loop_pass_count: 0,
        }
    );
}

#[test]
fn measures_nothing_rather_than_zero_without_usage_dates_or_tool_calls() {
    let unmeasured = StepRecord {
        started_at: None,
        usage: None,
        tool_calls: None,
        ..record("plan", StepState::Done)
    };
    let summary = workflow_summary(&[unmeasured], &shipped_catalogue());
    assert_eq!(
        (summary.tokens, summary.active_ms, summary.wait_ms, summary.tool_calls),
        (None, None, None, None)
    );
    assert_eq!((summary.done_step_count, summary.step_count), (1, 1));
}

#[test]
fn sums_up_what_was_measured_when_some_steps_were_not() {
    let without_usage_or_tool_calls = StepRecord {
        usage: None,
        tool_calls: None,
        ..record("plan", StepState::Done)
    };
    // Unreadable dates: neither its work nor its wait can be told.
    let without_dates = StepRecord {
        ended_at: None,
        ..record("tests", StepState::Done)
    };
    let steps = [without_usage_or_tool_calls, without_dates];
    let summary = workflow_summary(&steps, &shipped_catalogue());
    assert_eq!(
        (summary.tokens, summary.tool_calls, summary.active_ms, summary.wait_ms),
        (Some(tokens(1)), Some(5), Some(480_000), Some(120_000))
    );
}

#[test]
fn never_sums_up_a_negative_active_time() {
    let waited_longer_than_it_lasted = StepRecord {
        wait_ms: 700_000,
        ..record("plan", StepState::Done)
    };
    let summary = workflow_summary(&[waited_longer_than_it_lasted], &shipped_catalogue());
    assert_eq!((summary.active_ms, summary.wait_ms), (Some(0), Some(700_000)));
}
