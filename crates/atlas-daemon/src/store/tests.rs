// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The registry on a real SQLite database, in memory or in a file; also the records other tests start from.

use super::*;
use crate::catalogue::Catalogue;
use crate::clock::tests::TestClock;
use crate::contract::{REPORT_FIELD, TaskKind, TaskState};
use crate::forge::Reviews;
use crate::testing::ids;

pub(crate) fn step(brick_id: &str, state: StepState) -> NewStep {
    NewStep {
        brick_id: brick_id.to_owned(),
        name: brick_id.to_uppercase(),
        model: "sonnet".to_owned(),
        effort: None,
        state,
        pass: 1,
    }
}

pub(crate) fn new_agent(ticket_ref: &str, steps: Vec<NewStep>) -> NewAgent {
    NewAgent {
        ticket_ref: ticket_ref.to_owned(),
        title: format!("Travail {ticket_ref}"),
        repo_path: "/repos/shop".to_owned(),
        worktree_path: format!("/worktrees/{ticket_ref}"),
        branch: format!("feat/{ticket_ref}/work"),
        base_branch: "main".to_owned(),
        note: None,
        owns_worktree: true,
        mr_url: None,
        channel_id: None,
        steps,
    }
}

fn store() -> (Store, TestClock) {
    let clock = TestClock::new();
    (Store::in_memory(clock.clock()).expect("store"), clock)
}

fn workflow() -> Vec<NewStep> {
    vec![
        step("qualification", StepState::Current),
        step("plan", StepState::Upcoming),
        step("ship", StepState::Upcoming),
    ]
}

#[test]
fn creates_an_agent_on_its_current_step() {
    let (store, _) = store();
    let agent = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent");
    assert_eq!(
        (agent.status, agent.step_id.as_str()),
        (AgentStatus::Working, "qualification")
    );
    assert_eq!(agent.repo_name, "shop");
    assert_eq!(agent.steps[0].started_at.as_deref(), Some("2026-01-01T10:00:00.000Z"));
    assert_eq!(agent.steps[1].started_at, None);
    assert!(
        store
            .create_agent(&new_agent("SHOP-2", vec![step("plan", StepState::Upcoming)]))
            .is_err()
    );
}

#[test]
fn names_the_agent_after_its_declared_project() {
    let (store, _) = store();
    let repo = RepoRecord {
        name: "boutique".into(),
        path: "/repos/shop".into(),
        ticket_prefixes: vec!["shop".into()],
        base_branch: None,
    };
    assert_eq!(store.save_repo(&repo).expect("repo").ticket_prefixes, ["SHOP"]);
    assert_eq!(
        store
            .create_agent(&new_agent("SHOP-1", workflow()))
            .expect("agent")
            .repo_name,
        "boutique"
    );
}

#[test]
fn patches_only_the_given_fields_and_can_clear_one() {
    let (store, clock) = store();
    let agent = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent");
    clock.advance_minutes(1);
    let waiting = store
        .update_agent(
            &agent.id,
            AgentPatch {
                status: Some(AgentStatus::Waiting),
                status_reason: Some(Some("question".into())),
                ..AgentPatch::default()
            },
        )
        .expect("patch");
    assert_eq!(
        (waiting.status, waiting.status_reason.as_deref()),
        (AgentStatus::Waiting, Some("question"))
    );
    assert_eq!(waiting.updated_at, "2026-01-01T10:01:00.000Z");
    let cleared = store
        .update_agent(
            &agent.id,
            AgentPatch {
                status_reason: Some(None),
                ..AgentPatch::default()
            },
        )
        .expect("clear");
    assert_eq!((cleared.status, cleared.status_reason), (AgentStatus::Waiting, None));
}

#[test]
fn reads_each_agent_with_its_channel() {
    let (store, _) = store();
    let channel = store
        .create_channel(&NewChannel {
            title: "Compte boutique".to_owned(),
            is_title_chosen: false,
            repo_path: None,
            ticket_ref: Some("SHOP-10".to_owned()),
            origin: None,
        })
        .expect("channel");
    let grouped = store
        .create_agent(&NewAgent {
            channel_id: Some(channel.id.clone()),
            ..new_agent("SHOP-1", workflow())
        })
        .expect("agent");
    let alone = store.create_agent(&new_agent("SHOP-2", workflow())).expect("agent");
    let joined = grouped.channel.expect("channel");
    assert_eq!((joined.id, joined.title), (channel.id.clone(), channel.title.clone()));
    assert_eq!(alone.channel, None);
    assert_eq!(store.get_channel(&channel.id).expect("read"), Some(channel));
    assert_eq!(store.get_channel("channel-x").expect("read"), None);
}

#[test]
fn retires_the_permanent_channels_of_an_earlier_version_and_keeps_those_that_hold_something() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    drop(Store::open(&path, TestClock::new().clock()).expect("store"));
    Connection::open(&path)
        .expect("db")
        .execute_batch(
            "INSERT INTO channels (id, kind, title, repo_path, active_at, created_at) VALUES
               ('empty', 'upkeep', 'Entretien docs', '/repos/docs', '2026-01-01', '2026-01-01'),
               ('used', 'upkeep', 'Entretien shop', '/repos/shop', '2026-01-01', '2026-01-01');
             INSERT INTO messages (id, role, text, channel_id, created_at) VALUES ('m', 'user', 'Bonjour', 'used', '2026-01-01');
             INSERT INTO settings (scope, key, value) VALUES ('channel:empty', 'k', 'v'), ('channel:used', 'k', 'v');",
        )
        .expect("earlier registry");
    let store = Store::open(&path, TestClock::new().clock()).expect("migrated");
    let titles: Vec<String> = store
        .list_channels(false)
        .expect("channels")
        .into_iter()
        .map(|channel| channel.title)
        .collect();
    assert_eq!(titles, ["Entretien shop"]);
    let scopes: Vec<String> = store
        .list_settings()
        .expect("settings")
        .into_iter()
        .map(|(scope, ..)| scope)
        .collect();
    assert_eq!(scopes, ["channel:used"]);
}

#[test]
fn keeps_the_fields_of_a_step_in_the_order_they_were_handed() {
    let (store, _) = store();
    let agent = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent");
    let output: StepOutput = [("zeta", "last"), ("alpha", "first")]
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .into();
    let usage = StepUsage {
        input_tokens: 1,
        output_tokens: 2,
        cache_read_tokens: 3,
        cache_write_tokens: 4,
    };
    let patch = StepPatch {
        output: Some(Some(output)),
        usage: Some(Some(usage)),
        tool_calls: Some(Some(17)),
        findings: Some(Some(2)),
        ..StepPatch::default()
    };
    store.update_step(&agent.steps[0].id, patch).expect("patch");
    let step = &store.require_agent(&agent.id).expect("agent").steps[0];
    assert_eq!(
        step.output.as_ref().expect("output").keys().collect::<Vec<_>>(),
        ["zeta", "alpha"]
    );
    assert_eq!(
        (step.usage, step.tool_calls, step.findings),
        (Some(usage), Some(17), Some(2))
    );
}

#[test]
fn opens_a_registry_from_before_the_captures_and_the_test_environments() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    let repo = RepoRecord {
        name: "shop".into(),
        path: "/repos/shop".into(),
        ticket_prefixes: vec![],
        base_branch: None,
    };
    let store = Store::open(&path, TestClock::new().clock()).expect("store");
    store.save_repo(&repo).expect("project");
    drop(store);
    Connection::open(&path)
        .expect("db")
        .execute_batch("ALTER TABLE repos DROP COLUMN preview; DROP TABLE captures")
        .expect("earlier schema");
    let store = Store::open(&path, TestClock::new().clock()).expect("migrated");
    assert_eq!(store.captures("agent-1").expect("captures"), []);
    store.set_repo_preview("shop", Some("pnpm dev")).expect("command");
    let shop = store.get_repo("shop").expect("read").expect("project");
    assert_eq!(shop.preview.as_deref(), Some("pnpm dev"));
}

#[test]
fn takes_back_the_tickets_an_earlier_version_made_up() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    let store = Store::open(&path, TestClock::new().clock()).expect("store");
    let agent = |ticket_ref: &str| {
        let input = NewAgent {
            title: "Corriger l'envoi".to_owned(),
            ..new_agent(ticket_ref, workflow())
        };
        store.create_agent(&input).expect("agent").id
    };
    let (made_up, real) = (agent("corrigerLEnvoi"), agent("SHOP-1"));
    drop(store);
    let store = Store::open(&path, TestClock::new().clock()).expect("migrated");
    let ticket = |id: &str| store.require_agent(id).expect("agent").ticket().map(str::to_owned);
    assert_eq!((ticket(&made_up), ticket(&real)), (None, Some("SHOP-1".to_owned())));
}

#[test]
fn opens_a_registry_from_before_the_senders_and_the_discussions() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    let store = Store::open(&path, TestClock::new().clock()).expect("store");
    let post = |store: &Store, sender: Option<MessageSender>| {
        let extras = MessageExtras {
            topic: sender.as_ref().map(|_| MessageTopic::Handover),
            sender,
            ..MessageExtras::default()
        };
        store
            .add_message(MessageRole::User, "Bonjour", None, extras)
            .expect("message");
    };
    post(&store, None);
    drop(store);
    Connection::open(&path)
        .expect("db")
        .execute_batch(
            "ALTER TABLE messages DROP COLUMN sender; ALTER TABLE messages DROP COLUMN topic;
             ALTER TABLE channels DROP COLUMN discusses",
        )
        .expect("earlier schema");
    let store = Store::open(&path, TestClock::new().clock()).expect("migrated");
    post(&store, Some(MessageSender::MainThread));
    let senders: Vec<_> = store
        .list_messages(None)
        .expect("messages")
        .into_iter()
        .map(|message| (message.sender, message.topic))
        .collect();
    assert_eq!(
        senders,
        [
            (None, None),
            (Some(MessageSender::MainThread), Some(MessageTopic::Handover))
        ]
    );
    assert!(store.list_discussions().expect("discussions").is_empty());
}

#[test]
fn opens_a_registry_whose_merge_requests_never_named_their_target() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    let url = "https://gitlab.com/team/shop/-/merge_requests/2";
    let store = Store::open(&path, TestClock::new().clock()).expect("store");
    let id = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent").id;
    store.add_merge_requests(&id, &[url.to_owned()]).expect("link");
    drop(store);
    Connection::open(&path)
        .expect("db")
        .execute_batch(
            "ALTER TABLE merge_requests DROP COLUMN target_branch;
             ALTER TABLE merge_requests DROP COLUMN has_conflicts;
             ALTER TABLE merge_requests DROP COLUMN reviews;",
        )
        .expect("earlier schema");
    let store = Store::open(&path, TestClock::new().clock()).expect("migrated");
    let read = || store.require_agent(&id).expect("agent").merge_requests.remove(0);
    assert_eq!((read().target_branch, read().has_conflicts), (None, false));
    assert_eq!(read().reviews, Reviews::default());
    let reviews = Reviews {
        colleague_at: Some("2026-01-01T10:00:00.000Z".to_owned()),
        ..Reviews::default()
    };
    let reading = crate::forge::ForgeReading {
        reviews: reviews.clone(),
        has_conflicts: Some(true),
        ..crate::testing::reading()
    };
    store.save_reading(&id, url, &Ok(reading)).expect("reading");
    assert_eq!(
        (read().target_branch.as_deref(), read().has_conflicts),
        (Some("main"), true)
    );
    assert_eq!(read().reviews, reviews);
}

#[test]
fn keeps_the_machine_awake_on_its_own_for_who_had_turned_it_on() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    let key = "machine.keepAwake";
    let store = Store::open(&path, TestClock::new().clock()).expect("store");
    store.set_setting("", key, Some("on")).expect("earlier value");
    drop(store);
    let store = Store::open(&path, TestClock::new().clock()).expect("migrated");
    assert_eq!(store.get_setting("", key).expect("setting").as_deref(), Some("auto"));
}

#[test]
fn hands_the_tasks_of_an_earlier_version_to_the_plan_but_for_those_from_outside() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    drop(Store::open(&path, TestClock::new().clock()).expect("store"));
    let asked = r#"[{"author":"master"}]"#;
    let outside = r#"[{"author":"agent"},{"author":"external","label":"GitHub, team/shop 12"}]"#;
    let date = r#"[{"type":"date","at":"2099-01-01T09:00:00.000Z"}]"#;
    let rows = [
        ("proposed", asked, "[]", TaskState::Planned),
        ("due", outside, "[]", TaskState::Yours),
        ("pool", asked, "[]", TaskState::Planned),
        ("waiting", asked, "[]", TaskState::Planned),
        ("waiting", asked, date, TaskState::Waiting),
        ("running", outside, "[]", TaskState::Running),
        ("done", asked, "[]", TaskState::Done),
    ];
    let db = Connection::open(&path).expect("db");
    for (index, (state, origins, conditions, _)) in rows.iter().enumerate() {
        let content = format!(
            r#"{{"title":"T","summary":"","sections":[],"origins":{origins},"conditions":{conditions},
                "priority":"normal","isExplored":false,"isSmall":{}}}"#,
            index == 0
        );
        db.execute(
            "INSERT INTO tasks (id, state, content, created_at, updated_at) VALUES (?, ?, ?, '2026-01-01', '2026-01-01')",
            [&index.to_string(), *state, &content],
        )
        .expect("earlier task");
    }
    drop(db);
    for _ in 0..2 {
        let store = Store::open(&path, TestClock::new().clock()).expect("migrated");
        for (index, (state, .., expected)) in rows.iter().enumerate() {
            let task = store.require_task(&index.to_string()).expect("task");
            assert_eq!(task.state, *expected, "{state}");
            let kind = if index == 0 { TaskKind::Fix } else { TaskKind::Change };
            assert_eq!((task.content.kind, task.content.is_sorted), (kind, false));
        }
    }
}

#[test]
fn reads_the_decisions_an_earlier_version_kept_under_another_name_of_the_user() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    drop(Store::open(&path, TestClock::new().clock()).expect("store"));
    let db = Connection::open(&path).expect("db");
    db.execute_batch(
        "INSERT INTO decisions (id, channel_id, author, subject, choice, created_at)
         VALUES ('1', 'c', 'master', 'Format', 'CSV', '2026-01-01')",
    )
    .expect("earlier decision");
    drop(db);
    let store = Store::open(&path, TestClock::new().clock()).expect("migrated");
    let authors: Vec<_> = store
        .list_decisions("c")
        .expect("decisions")
        .iter()
        .map(|decision| decision.author)
        .collect();
    assert_eq!(authors, [crate::contract::DecisionAuthor::User]);
}

#[test]
fn opens_a_registry_whose_steps_never_counted_their_tool_calls() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    let agent_id = {
        let store = Store::open(&path, TestClock::new().clock()).expect("store");
        store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent").id
    };
    Connection::open(&path)
        .expect("db")
        .execute_batch("ALTER TABLE agent_steps DROP COLUMN tool_calls")
        .expect("earlier schema");
    let store = Store::open(&path, TestClock::new().clock()).expect("migrated");
    let step_id = store.require_agent(&agent_id).expect("agent").steps[0].id.clone();
    assert_eq!(store.require_agent(&agent_id).expect("agent").steps[0].tool_calls, None);
    let patch = StepPatch {
        tool_calls: Some(Some(3)),
        ..StepPatch::default()
    };
    store.update_step(&step_id, patch).expect("patch");
    assert_eq!(
        store.require_agent(&agent_id).expect("agent").steps[0].tool_calls,
        Some(3)
    );
}

#[test]
fn shows_the_report_of_the_last_finished_step_that_wrote_one() {
    let (store, _) = store();
    let agent = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent");
    assert_eq!(to_agent_view(&agent, &Catalogue::default()).report, None);
    let output: StepOutput = [
        ("summary".to_owned(), "Écrit".to_owned()),
        (REPORT_FIELD.to_owned(), "# Rapport".to_owned()),
    ]
    .into();
    let patch = StepPatch {
        state: Some(StepState::Done),
        ended_at: Some(Some("2026-01-01T10:05:00.000Z".into())),
        output: Some(Some(output)),
        ..StepPatch::default()
    };
    store.update_step(&agent.steps[0].id, patch).expect("patch");
    let view = to_agent_view(&store.require_agent(&agent.id).expect("agent"), &Catalogue::default());
    // The step shows what else it delivered; its report is shown apart.
    let delivered: Vec<(&str, &str)> = view.steps[0]
        .delivered
        .iter()
        .map(|field| (field.name.as_str(), field.text.as_str()))
        .collect();
    assert_eq!(delivered, [("summary", "Écrit")]);
    let report = view.report.expect("report");
    assert_eq!(
        (report.step_name.as_str(), report.markdown.as_str()),
        ("QUALIFICATION", "# Rapport")
    );
}

#[test]
fn inserts_a_step_after_another_and_shifts_the_rest() {
    let (store, _) = store();
    let agent = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent");
    store
        .insert_step_after(&agent.id, &agent.steps[0].id, &step("tests", StepState::Upcoming))
        .expect("insert");
    let bricks: Vec<String> = store
        .require_agent(&agent.id)
        .expect("agent")
        .steps
        .into_iter()
        .map(|step| step.brick_id)
        .collect();
    assert_eq!(bricks, ["qualification", "tests", "plan", "ship"]);
    assert!(
        store
            .insert_step_after(&agent.id, "ghost", &step("tests", StepState::Upcoming))
            .is_err()
    );
}

#[test]
fn replaces_the_steps_not_started_and_keeps_the_dropped_ones_as_skipped() {
    let (store, _) = store();
    let agent = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent");
    store
        .replace_upcoming_steps(
            &agent.id,
            &[step("plan", StepState::Skipped)],
            &[step("ship", StepState::Upcoming)],
        )
        .expect("replace");
    let steps: Vec<(String, StepState)> = store
        .require_agent(&agent.id)
        .expect("agent")
        .steps
        .into_iter()
        .map(|step| (step.brick_id, step.state))
        .collect();
    assert_eq!(
        steps,
        [
            ("qualification".to_owned(), StepState::Current),
            ("plan".to_owned(), StepState::Skipped),
            ("ship".to_owned(), StepState::Upcoming)
        ]
    );
}

#[test]
fn finds_the_latest_session_of_a_group_until_it_is_retired() {
    let (store, clock) = store();
    let agent = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent");
    let session = |id: &str, model: &str| NewSession {
        id: id.to_owned(),
        agent_id: agent.id.clone(),
        group: "build".to_owned(),
        model: model.to_owned(),
        effort: None,
        step_id: "plan".to_owned(),
    };
    store.create_session(&session("s1", "sonnet")).expect("s1");
    clock.advance_minutes(1);
    store.create_session(&session("s2", "sonnet")).expect("s2");
    store.create_session(&session("s3", "opus")).expect("s3");
    assert_eq!(
        store
            .find_group_session(&agent.id, "build", "sonnet", None)
            .expect("find")
            .expect("session")
            .id,
        "s2"
    );
    store.end_session("s2", "exited").expect("end");
    store.end_session("s2", "again").expect("end twice");
    assert_eq!(
        store
            .get_session("s2")
            .expect("get")
            .expect("session")
            .outcome
            .as_deref(),
        Some("exited")
    );
    store.reopen_session("s2").expect("reopen");
    assert_eq!(store.get_session("s2").expect("get").expect("session").ended_at, None);
    store.retire_sessions(&agent.id).expect("retire");
    assert!(
        store
            .find_group_session(&agent.id, "build", "sonnet", None)
            .expect("find")
            .is_none()
    );
    assert_eq!(store.list_sessions(&agent.id).expect("list").len(), 3);
}

#[test]
fn resumes_only_a_session_opened_with_the_same_effort() {
    let (store, clock) = store();
    let agent = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent");
    for (id, effort) in [("none", None), ("high", Some(Effort::High)), ("low", Some(Effort::Low))] {
        let session = NewSession {
            id: id.to_owned(),
            agent_id: agent.id.clone(),
            group: "build".to_owned(),
            model: "sonnet".to_owned(),
            effort,
            step_id: "plan".to_owned(),
        };
        store.create_session(&session).expect("session");
        clock.advance_minutes(1);
    }
    let found = |effort| {
        store
            .find_group_session(&agent.id, "build", "sonnet", effort)
            .expect("find")
            .map(|session| session.id)
    };
    assert_eq!(found(None).as_deref(), Some("none"));
    assert_eq!(found(Some(Effort::High)).as_deref(), Some("high"));
    assert_eq!(found(Some(Effort::Low)).as_deref(), Some("low"));
    assert_eq!(found(Some(Effort::Max)), None);
}

#[test]
fn keeps_the_effort_of_a_step_across_a_reload() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    let steps = vec![NewStep {
        effort: Some(Effort::Xhigh),
        ..step("qualification", StepState::Current)
    }];
    let agent_id = {
        let store = Store::open(&path, TestClock::new().clock()).expect("store");
        store.create_agent(&new_agent("SHOP-1", steps)).expect("agent").id
    };
    let store = Store::open(&path, TestClock::new().clock()).expect("reopen");
    let agent = store.require_agent(&agent_id).expect("agent");
    assert_eq!(agent.steps[0].effort, Some(Effort::Xhigh));
}

#[test]
fn opens_a_registry_created_before_the_reasoning_effort() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    let agent_id = {
        let store = Store::open(&path, TestClock::new().clock()).expect("store");
        store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent").id
    };
    Connection::open(&path)
        .expect("db")
        .execute_batch(&format!(
            "ALTER TABLE agent_steps DROP COLUMN effort;
             ALTER TABLE sessions DROP COLUMN effort;
             INSERT INTO sessions (id, agent_id, role, group_id, model, step_id, started_at)
               VALUES ('old', '{agent_id}', '', 'build', 'sonnet', 'plan', '2026-01-01T10:00:00.000Z');"
        ))
        .expect("earlier schema");
    let store = Store::open(&path, TestClock::new().clock()).expect("migrated");
    let agent = store.require_agent(&agent_id).expect("agent");
    assert!(agent.steps.iter().all(|step| step.effort.is_none()));
    let old = store
        .find_group_session(&agent_id, "build", "sonnet", None)
        .expect("find")
        .expect("session");
    assert_eq!(old.id, "old");
}

#[test]
fn lists_the_messages_after_a_date_with_their_card_and_actions() {
    let (store, clock) = store();
    store
        .add_message(MessageRole::User, "avant", None, MessageExtras::default())
        .expect("before");
    clock.advance_minutes(1);
    let cleared_at = iso((clock.clock())());
    clock.advance_minutes(1);
    let card = MessageCard {
        merge_requests: Vec::new(),
        detail: None,
        report: None,
        ticket_ref: Some("SHOP-1".into()),
        steps: vec![CardStep {
            name: "Plan".into(),
            state: StepState::Current,
        }],
    };
    let extras = MessageExtras {
        kind: Some(MessageKind::Launch),
        card: Some(card.clone()),
        actions: vec![MessageAction::Session],
        ..MessageExtras::default()
    };
    store
        .add_message(MessageRole::Assistant, "après", None, extras)
        .expect("after");
    assert_eq!(store.list_messages(None).expect("all").len(), 2);
    let recent = store.list_messages(Some(&cleared_at)).expect("recent");
    assert_eq!(recent.len(), 1);
    assert_eq!(
        (recent[0].kind, recent[0].card.as_ref(), recent[0].actions.as_slice()),
        (MessageKind::Launch, Some(&card), [MessageAction::Session].as_slice())
    );
}

use crate::contract::CardStep;

#[test]
fn delivers_a_broadcast_once_and_only_to_agents_created_before_it() {
    let (store, clock) = store();
    let early = store.create_agent(&new_agent("SHOP-1", workflow())).expect("early");
    clock.advance_minutes(1);
    store.add_broadcast("stop pushing").expect("broadcast");
    clock.advance_minutes(1);
    let late = store.create_agent(&new_agent("SHOP-2", workflow())).expect("late");
    assert_eq!(
        store.take_pending_broadcasts(&early.id).expect("first"),
        ["stop pushing"]
    );
    assert!(store.take_pending_broadcasts(&early.id).expect("second").is_empty());
    assert!(store.take_pending_broadcasts(&late.id).expect("late").is_empty());
}

#[test]
fn keeps_the_memory_and_setup_of_a_project_when_it_is_saved_again() {
    let (store, _) = store();
    let repo = RepoRecord {
        name: "shop".into(),
        path: "/repos/shop".into(),
        ticket_prefixes: vec![],
        base_branch: None,
    };
    store.save_repo(&repo).expect("save");
    assert!(
        store
            .set_repo_notes("shop", &["host is api.test".to_owned()])
            .expect("notes")
    );
    assert!(store.set_repo_setup("shop", Some("pnpm install")).expect("setup"));
    assert!(!store.set_repo_setup("ghost", None).expect("unknown"));
    let saved = store
        .save_repo(&RepoRecord {
            base_branch: Some("develop".into()),
            ..repo.clone()
        })
        .expect("again");
    assert_eq!(
        (saved.notes.as_slice(), saved.setup.as_deref()),
        (["host is api.test".to_owned()].as_slice(), Some("pnpm install"))
    );
    assert_eq!(saved.base_branch.as_deref(), Some("develop"));
    // A project renamed at the same path replaces the old one, and keeps its memory and setup.
    let renamed = store
        .save_repo(&RepoRecord {
            name: "boutique".into(),
            ..repo
        })
        .expect("rename");
    assert_eq!(
        (renamed.notes.as_slice(), renamed.setup.as_deref()),
        (["host is api.test".to_owned()].as_slice(), Some("pnpm install"))
    );
    assert_eq!(
        store
            .list_repos()
            .expect("list")
            .iter()
            .map(|repo| repo.name.as_str())
            .collect::<Vec<_>>(),
        ["boutique"]
    );
    assert!(store.remove_repo("boutique").expect("remove"));
}

#[test]
fn stores_values_by_key() {
    let (store, _) = store();
    assert_eq!(store.get_value("k").expect("get"), None);
    store.set_value("k", "1").expect("set");
    store.set_value("k", "2").expect("overwrite");
    assert_eq!(store.get_value("k").expect("get").as_deref(), Some("2"));
    store.delete_value("k").expect("delete");
    assert_eq!(store.get_value("k").expect("get"), None);
}

#[test]
fn gives_the_agents_of_the_single_workflow_their_own_steps() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    {
        let legacy = Connection::open(&path).expect("legacy");
        legacy
            .execute_batch(
                "CREATE TABLE agents (id TEXT PRIMARY KEY, ticket_ref TEXT NOT NULL, title TEXT NOT NULL, repo_path TEXT NOT NULL,
                   worktree_path TEXT NOT NULL, branch TEXT NOT NULL, step_id TEXT NOT NULL, status TEXT NOT NULL, status_reason TEXT,
                   step_started_at TEXT NOT NULL, step_wait_ms INTEGER NOT NULL DEFAULT 0, waiting_since TEXT, mr_url TEXT,
                   live_session_id TEXT, approval_requested INTEGER NOT NULL DEFAULT 0, threshold_alerted INTEGER NOT NULL DEFAULT 0,
                   note TEXT, stop_blocks INTEGER NOT NULL DEFAULT 0, last_summary TEXT, created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
                 CREATE TABLE sessions (id TEXT PRIMARY KEY, agent_id TEXT NOT NULL, role TEXT NOT NULL, model TEXT NOT NULL,
                   step_id TEXT NOT NULL, started_at TEXT NOT NULL, ended_at TEXT, outcome TEXT);
                 INSERT INTO agents (id, ticket_ref, title, repo_path, worktree_path, branch, step_id, status, step_started_at, last_summary, mr_url, created_at, updated_at)
                   VALUES ('a1', 'SHOP-1', 'Old', '/repos/shop', '/wt', 'feat/x', 'tests', 'working', '2025-01-01T00:00:00.000Z', 'done so far', NULL, '2025-01-01T00:00:00.000Z', '2025-01-01T00:00:00.000Z'),
                          ('a2', 'SHOP-2', 'Gone', '/repos/shop', '/wt2', 'feat/y', 'verification', 'done', '2025-01-01T00:00:00.000Z', NULL, 'https://gitlab.com/team/shop/-/merge_requests/2', '2025-01-02T00:00:00.000Z', '2025-01-02T00:00:00.000Z');
                 INSERT INTO sessions VALUES ('s1', 'a1', 'reviewer', 'opus', 'review', '2025-01-01T00:00:00.000Z', NULL, NULL),
                                             ('s2', 'a1', 'author', 'sonnet', 'tests', '2025-01-01T00:00:00.000Z', NULL, NULL);",
            )
            .expect("legacy schema");
    }
    let store = Store::open(&path, TestClock::new().clock()).expect("store");
    let agent = store.require_agent("a1").expect("agent");
    let states: Vec<(&str, StepState)> = agent
        .steps
        .iter()
        .map(|step| (step.brick_id.as_str(), step.state))
        .collect();
    assert_eq!(
        states,
        [
            ("qualification", StepState::External),
            ("plan", StepState::External),
            ("implementation", StepState::External),
            ("tests", StepState::Current),
            ("review", StepState::Upcoming),
            ("ship", StepState::Upcoming)
        ]
    );
    assert_eq!(
        agent.steps[2]
            .output
            .as_ref()
            .and_then(|output| output.get("summary"))
            .map(String::as_str),
        Some("done so far")
    );
    assert_eq!((agent.base_branch.as_str(), agent.owns_worktree), ("main", true));
    assert_eq!(agent.channel.expect("channel").title, "Old");
    let done = store.require_agent("a2").expect("done");
    assert_eq!((done.step_id.as_str(), done.steps[5].state), ("ship", StepState::Done));
    // The single merge request of an earlier version moves to the table of all of them.
    let urls: Vec<&str> = done
        .merge_requests
        .iter()
        .map(|merge_request| merge_request.url.as_str())
        .collect();
    assert_eq!(urls, ["https://gitlab.com/team/shop/-/merge_requests/2"]);
    assert!(agent.merge_requests.is_empty());
    let groups: Vec<String> = store
        .list_sessions("a1")
        .expect("sessions")
        .into_iter()
        .map(|session| session.group)
        .collect();
    assert_eq!(groups, ["review", "build"]);
    // Opening it again changes nothing.
    drop(store);
    let reopened = Store::open(&path, TestClock::new().clock()).expect("reopen");
    assert_eq!(reopened.require_agent("a1").expect("agent").steps.len(), 6);
    assert_eq!(reopened.require_agent("a2").expect("done").merge_requests.len(), 1);
    assert_eq!(reopened.ticket_move("https://example.com").expect("table"), None);
}

#[test]
fn adds_what_a_pending_plan_needs_to_a_database_created_before_it() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    let id = {
        let store = Store::open(&path, TestClock::new().clock()).expect("store");
        let id = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent").id;
        store
            .db()
            .execute_batch(
                "ALTER TABLE agent_steps DROP COLUMN submitted_at;
                 ALTER TABLE agent_steps DROP COLUMN submissions;",
            )
            .expect("earlier schema");
        id
    };
    let store = Store::open(&path, TestClock::new().clock()).expect("migrated");
    let step = store.require_agent(&id).expect("agent").steps.remove(0);
    assert_eq!((step.submitted_at.as_deref(), step.submissions), (None, 0));
    store
        .update_step(
            &step.id,
            StepPatch {
                submitted_at: Some(Some("2026-01-01T10:00:00.000Z".to_owned())),
                submissions: Some(1),
                ..StepPatch::default()
            },
        )
        .expect("submit");
    drop(store);
    let reopened = Store::open(&path, TestClock::new().clock()).expect("reopen");
    let step = reopened.require_agent(&id).expect("agent").steps.remove(0);
    assert_eq!(
        (step.submitted_at.as_deref(), step.submissions),
        (Some("2026-01-01T10:00:00.000Z"), 1)
    );
}

/// A registry as it was before the channels: a feature with a live and an archived agent, one with
/// only an archived agent, and an agent on its own.
fn registry_before_channels(path: &Path) -> Vec<String> {
    let store = Store::open(path, TestClock::new().clock()).expect("store");
    let ids: Vec<String> = ["SHOP-1", "SHOP-2", "SHOP-3", "SHOP-4"]
        .map(|ticket| store.create_agent(&new_agent(ticket, workflow())).expect("agent").id)
        .into();
    let proposal = MessageExtras {
        kind: Some(MessageKind::Catalogue),
        actions: vec![MessageAction::ApplyCatalogueChange {
            change: crate::contract::CatalogueChange::Disable { id: "plan".into() },
            decision: None,
        }],
        ..MessageExtras::default()
    };
    store
        .add_message(MessageRole::User, "ancien fil", None, MessageExtras::default())
        .expect("message");
    store
        .add_message(MessageRole::Assistant, "proposition", None, proposal)
        .expect("proposal");
    store
        .db()
        .execute_batch(&format!(
            "INSERT INTO features (id, title, epic_ref, created_at) VALUES
               ('f1', 'Panier', 'SHOP-10', '2026-01-01T10:00:00.000Z'), ('f2', 'Ancien', NULL, '2026-01-01T10:00:00.000Z');
             UPDATE agents SET feature_id = 'f1' WHERE id IN ('{0}', '{1}');
             UPDATE agents SET feature_id = 'f2' WHERE id = '{2}';
             UPDATE agents SET archived_at = '2026-01-01T10:00:00.000Z' WHERE id IN ('{1}', '{2}');
             PRAGMA user_version = 0;",
            ids[0], ids[1], ids[2]
        ))
        .expect("earlier registry");
    ids
}

#[test]
fn turns_the_board_of_an_earlier_version_into_channels_and_keeps_a_copy() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    let ids = registry_before_channels(&path);
    let store = Store::open(&path, TestClock::new().clock()).expect("converted");
    let channel_of = |id: &str| {
        let agent = store.require_agent(id).expect("agent");
        store
            .require_channel(&agent.channel.expect("channel").id)
            .expect("channel")
    };
    let feature = channel_of(&ids[0]);
    assert_eq!(
        (feature.title.as_str(), feature.ticket_ref.as_deref()),
        ("Panier", Some("SHOP-10"))
    );
    assert_eq!(
        channel_of(&ids[1]).id,
        feature.id,
        "an archived agent follows its feature"
    );
    assert!(feature.archived_at.is_none());
    assert!(channel_of(&ids[2]).archived_at.is_some());
    assert_eq!(channel_of(&ids[3]).title, "Travail SHOP-4");
    let texts: Vec<String> = store
        .list_messages(None)
        .expect("messages")
        .into_iter()
        .map(|message| message.text)
        .collect();
    assert_eq!(texts, ["proposition"], "only what the user has not decided is kept");
    assert!(store.get_value(CONVERTED_KEY).expect("value").is_some());

    let copy = Connection::open(dir.path().join("atlas-before-channels.db")).expect("copy");
    let messages: i64 = copy
        .query_row("SELECT COUNT(*) FROM messages", [], |row| row.get(0))
        .expect("count");
    assert_eq!(messages, 2);
}

#[test]
fn leaves_the_registry_as_it_was_when_the_conversion_fails() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("atlas.db");
    registry_before_channels(&path);
    Connection::open(&path)
        .expect("db")
        .execute_batch(
            "CREATE TRIGGER broken BEFORE UPDATE OF channel_id ON agents WHEN NEW.ticket_ref = 'SHOP-4'
             BEGIN SELECT RAISE(ABORT, 'broken'); END;",
        )
        .expect("trigger");
    let Err(error) = Store::open(&path, TestClock::new().clock()) else {
        panic!("the conversion passed");
    };
    assert!(error.to_string().contains("atlas-before-channels.db"), "{error}");
    let db = Connection::open(&path).expect("db");
    let count = |sql: &str| -> i64 { db.query_row(sql, [], |row| row.get(0)).expect("count") };
    assert_eq!(count("SELECT COUNT(*) FROM channels"), 0);
    assert_eq!(count("SELECT COUNT(*) FROM agents WHERE channel_id IS NOT NULL"), 0);
    assert_eq!(count("SELECT COUNT(*) FROM messages"), 2);
}

#[test]
fn records_each_merge_request_of_an_agent_once() {
    let (store, _) = store();
    let agent = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent");
    let urls = ids(&[
        "https://github.com/cairn/shop/pull/1",
        "https://gitlab.com/team/api/-/merge_requests/2",
    ]);
    assert_eq!(
        store.add_merge_requests(&agent.id, &urls[..1]).expect("first"),
        urls[..1]
    );
    assert_eq!(store.add_merge_requests(&agent.id, &urls).expect("both"), urls[1..]);
    let recorded: Vec<String> = store
        .require_agent(&agent.id)
        .expect("agent")
        .merge_requests
        .into_iter()
        .map(|merge_request| merge_request.url)
        .collect();
    assert_eq!(recorded, urls);
}

#[test]
fn leaves_out_a_row_it_cannot_read_instead_of_failing_the_list() {
    let (store, _) = store();
    let kept = store.create_agent(&new_agent("SHOP-1", workflow())).expect("kept");
    let unreadable = store
        .create_agent(&new_agent("SHOP-2", workflow()))
        .expect("unreadable");
    store
        .add_message(MessageRole::User, "lisible", None, MessageExtras::default())
        .expect("readable");
    store
        .add_message(MessageRole::User, "illisible", None, MessageExtras::default())
        .expect("unreadable");
    {
        let db = store.db();
        db.execute("UPDATE agents SET status = 'dreaming' WHERE id = ?", [&unreadable.id])
            .expect("status");
        db.execute("UPDATE messages SET kind = 'hologram' WHERE text = 'illisible'", [])
            .expect("kind");
    }
    let ids: Vec<String> = store
        .list_agents(true)
        .expect("agents")
        .into_iter()
        .map(|agent| agent.id)
        .collect();
    assert_eq!(ids, [kept.id]);
    let texts: Vec<String> = store
        .list_messages(None)
        .expect("messages")
        .into_iter()
        .map(|message| message.text)
        .collect();
    assert_eq!(texts, ["lisible"]);
}

#[test]
fn reads_back_every_kind_of_message_and_a_card_stored_before_its_detail() {
    let (store, _clock) = store();
    for kind in MessageKind::ALL {
        let extras = MessageExtras {
            kind: Some(kind),
            ..MessageExtras::default()
        };
        let stored = store
            .add_message(MessageRole::Assistant, "carte", None, extras)
            .expect("stored");
        assert_eq!(stored.kind, kind);
    }
    let old: MessageCard = serde_json::from_str(r#"{"ticketRef":"SHOP-1","steps":[]}"#).expect("old card");
    assert_eq!((old.ticket_ref.as_deref(), old.detail), (Some("SHOP-1"), None));
}

#[test]
fn reads_for_the_usage_report_the_steps_closed_and_the_runs_made_since_a_date() {
    let (store, clock) = store();
    let agent = store.create_agent(&new_agent("SHOP-1", workflow())).expect("agent");
    let close = |index: usize, state: StepState, ended_at: &str| {
        let patch = StepPatch {
            state: Some(state),
            ended_at: Some(Some(ended_at.to_owned())),
            ..StepPatch::default()
        };
        store.update_step(&agent.steps[index].id, patch).expect("patch");
    };
    let run = OrchestratorRun {
        kind: OrchestratorRunKind::Chat,
        model: "haiku".to_owned(),
        usage: StepUsage {
            input_tokens: 1,
            output_tokens: 2,
            cache_read_tokens: 3,
            cache_write_tokens: 4,
        },
        turns: 1,
        duration_ms: 500,
    };
    store.add_orchestrator_run(&run).expect("early run");
    clock.advance_minutes(2 * 24 * 60);
    store.add_orchestrator_run(&run).expect("late run");
    close(0, StepState::Done, "2026-01-01T11:00:00.000Z");
    // A step dropped from the workflow has an end too, and is not counted.
    close(1, StepState::Skipped, "2026-01-03T11:00:00.000Z");
    // A step still running is not either.
    let archive = AgentPatch {
        archived_at: Some(Some("2026-01-03T12:00:00.000Z".to_owned())),
        ..AgentPatch::default()
    };
    store.update_agent(&agent.id, archive).expect("archive");

    let steps = store.usage_steps(None).expect("steps");
    assert_eq!(steps.len(), 1);
    assert_eq!(
        (
            steps[0].brick_id.as_str(),
            steps[0].repo_name.as_str(),
            steps[0].is_archived,
            steps[0].usage
        ),
        ("qualification", "shop", true, None)
    );
    assert_eq!(store.usage_orchestrator_runs(None).expect("runs").len(), 2);

    let since = Some("2026-01-01T11:00:00.000Z");
    assert_eq!(store.usage_steps(since).expect("steps").len(), 1);
    let late = store.usage_orchestrator_runs(since).expect("runs");
    assert_eq!(late.len(), 1);
    assert_eq!(
        (late[0].model.as_str(), late[0].usage, late[0].duration_ms),
        ("haiku", run.usage, 500)
    );
    assert_eq!(store.usage_steps(Some("2026-01-01T11:00:00.001Z")).expect("steps"), []);

    let repo = RepoRecord {
        name: "boutique".into(),
        path: "/repos/shop".into(),
        ticket_prefixes: Vec::new(),
        base_branch: None,
    };
    store.save_repo(&repo).expect("repo");
    assert_eq!(store.usage_steps(None).expect("steps")[0].repo_name, "boutique");
}

#[test]
fn reads_the_threads_and_answers_saved_by_an_earlier_version() {
    let threads: Vec<ForgeThread> = serde_json::from_str(
        r#"[{"id":"d1","url":"u","author":"bob","excerpt":"e","path":null,"line":null,"lastNoteId":"n1","lastNoteAt":""}]"#,
    )
    .expect("threads");
    let merge_request = MergeRequestRecord {
        threads,
        ..MergeRequestRecord::default()
    };
    assert_eq!(merge_request.pending_threads().count(), 1);
    let answer: ThreadAnswer = serde_json::from_str(r#"{"noteId":"n1","answeredAt":""}"#).expect("answer");
    assert!(!answer.is_silent);
}
