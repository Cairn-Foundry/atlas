// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The orchestrator with a scripted model in place of `claude -p`.

use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

use super::runner::parse_claude_output;
use super::*;
use crate::catalogue::LiveCatalogue;
use crate::contract::{CreateAgentInput, DeliveryRef, MessageAction, MessageKind, StepUsage};
use crate::language::Language;
use crate::mcp::{Hands, McpServer};
use crate::service::Errand;
use crate::store::RepoRecord;
use crate::testing::{Env, planned, settle};

/// A runner that records what it is asked and answers what the test scripted.
#[derive(Clone, Default)]
struct Script {
    runs: Arc<Mutex<Vec<ClaudeRun>>>,
    answers: Arc<Mutex<Vec<std::result::Result<ClaudeResult, String>>>>,
    /// When set, a run waits here until the test lets it go.
    gate: Option<Arc<tokio::sync::Semaphore>>,
    /// Prompts of the runs given up before they answered.
    dropped: Arc<Mutex<Vec<String>>>,
}

/// Notes the run it stands for when its future is dropped before it answers.
struct DropFlag {
    prompt: Option<String>,
    dropped: Arc<Mutex<Vec<String>>>,
}

impl Drop for DropFlag {
    fn drop(&mut self) {
        if let Some(prompt) = self.prompt.take() {
            self.dropped.lock().expect("dropped").push(prompt);
        }
    }
}

impl Script {
    fn gated() -> Self {
        Self {
            gate: Some(Arc::new(tokio::sync::Semaphore::new(0))),
            ..Self::default()
        }
    }

    fn answer(&self, result: ClaudeResult) {
        self.answers.lock().expect("answers").push(Ok(result));
    }

    fn fail(&self, reason: &str) {
        self.answers.lock().expect("answers").push(Err(reason.to_owned()));
    }

    /// Lets `count` waiting runs go.
    fn release(&self, count: usize) {
        self.gate.as_ref().expect("a gated script").add_permits(count);
    }

    fn runs(&self) -> Vec<ClaudeRun> {
        self.runs.lock().expect("runs").clone()
    }

    fn dropped(&self) -> Vec<String> {
        self.dropped.lock().expect("dropped").clone()
    }

    fn runner(&self) -> ClaudeRunner {
        let script = self.clone();
        Arc::new(move |run| {
            let script = script.clone();
            Box::pin(async move {
                let mut flag = DropFlag {
                    prompt: Some(run.prompt.clone()),
                    dropped: Arc::clone(&script.dropped),
                };
                script.runs.lock().expect("runs").push(run);
                if let Some(gate) = &script.gate {
                    gate.acquire().await.expect("gate").forget();
                }
                flag.prompt = None;
                let mut answers = script.answers.lock().expect("answers");
                if answers.is_empty() {
                    Ok(said("C'est noté.", "orch-1"))
                } else {
                    answers.remove(0)
                }
            })
        })
    }
}

fn said(text: &str, session_id: &str) -> ClaudeResult {
    ClaudeResult {
        text: text.to_owned(),
        session_id: Some(session_id.to_owned()),
        ..ClaudeResult::default()
    }
}

fn with_context(tokens: u64) -> ClaudeResult {
    let usage = StepUsage {
        input_tokens: tokens,
        output_tokens: 10,
        cache_read_tokens: tokens,
        cache_write_tokens: 0,
    };
    ClaudeResult {
        usage: Some(usage),
        turns: Some(2),
        duration_ms: Some(900),
        ..said("Réponse.", "orch-1")
    }
}

fn orchestrator(env: &Env, script: &Script) -> Orchestrator {
    Orchestrator::new(
        env.store.clone(),
        env.service.clone(),
        script.runner(),
        &env.config,
        env.clock.clock(),
    )
}

/// What most tests look at: the main thread.
impl Orchestrator {
    fn is_busy(&self) -> bool {
        self.activity(&None).is_busy
    }

    fn queued_message_ids(&self) -> Vec<String> {
        self.activity(&None).queued_message_ids
    }

    fn stoppable_run_id(&self) -> Option<String> {
        self.activity(&None).stoppable_run_id
    }

    fn main_run_actions(&self) -> Option<RunActions> {
        self.run_actions(&None)
    }
}

fn runner_link() -> RunnerLink {
    RunnerLink {
        daemon_url: "http://127.0.0.1:1".to_owned(),
        token: "token".to_owned(),
        hook_executable: "atlas-daemon".to_owned(),
    }
}

/// A run of the main thread, as the runner receives it.
fn main_run(prompt: &str) -> ClaudeRun {
    ClaudeRun {
        prompt: prompt.to_owned(),
        resume_id: None,
        scope: RunScope::Thread(None),
        model: "sonnet".to_owned(),
        role: String::new(),
    }
}

/// A message of the master as the daemon takes it: stored, then its run sent without waiting for it.
fn post(env: &Env, orchestrator: &Orchestrator, text: &str) -> tokio::task::JoinHandle<()> {
    env.clock.advance_ms(10);
    env.store
        .add_message(MessageRole::User, text, None, MessageExtras::default())
        .expect("message");
    tokio::spawn(orchestrator.chat(None, text.to_owned(), Vec::new(), Vec::new()))
}

fn prompts(script: &Script) -> Vec<String> {
    script.runs().into_iter().map(|run| run.prompt).collect()
}

fn texts(env: &Env) -> Vec<String> {
    env.messages().into_iter().map(|message| message.text).collect()
}

#[tokio::test]
async fn keeps_one_chat_session_across_messages_and_posts_its_replies() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    orchestrator
        .chat(None, "Lance PROJ-1".to_owned(), Vec::new(), Vec::new())
        .await;
    orchestrator
        .chat(None, "Et PROJ-2 ?".to_owned(), Vec::new(), Vec::new())
        .await;
    let runs = script.runs();
    assert_eq!(
        (runs[0].prompt.as_str(), runs[0].resume_id.as_deref()),
        ("Lance PROJ-1", None)
    );
    assert_eq!(
        (runs[1].prompt.as_str(), runs[1].resume_id.as_deref()),
        ("Et PROJ-2 ?", Some("orch-1"))
    );
    assert_eq!(texts(&env), ["C'est noté.", "C'est noté."]);
    assert!(!orchestrator.is_busy());
}

#[tokio::test]
async fn answers_in_its_own_words_when_the_run_says_nothing() {
    let (env, script) = (Env::new(), Script::default());
    script.answer(said("  ", "orch-1"));
    script.answer(ClaudeResult {
        is_error: true,
        ..said("", "orch-1")
    });
    let orchestrator = orchestrator(&env, &script);
    orchestrator.chat(None, "a".to_owned(), Vec::new(), Vec::new()).await;
    orchestrator.chat(None, "b".to_owned(), Vec::new(), Vec::new()).await;
    assert_eq!(texts(&env), ["C'est fait.", "Je n'ai pas pu traiter ce message."]);
}

#[tokio::test]
async fn gives_the_orchestrator_the_context_of_the_agents_mentioned_with_at() {
    let (env, script) = (Env::new(), Script::default());
    let agent = env.launch_default().await;
    let orchestrator = orchestrator(&env, &script);
    let mentions = vec![agent.id.clone(), "ghost".to_owned(), agent.id.clone()];
    orchestrator
        .chat(None, "Où en est-il ?".to_owned(), mentions, Vec::new())
        .await;
    assert_eq!(
        script.runs()[0].prompt,
        format!(
            "Où en est-il ?\n\nAgents mentioned:\n- PROJ-224 (Relances par e-mail): agentId {}, step Qualification, status working",
            agent.id
        )
    );
}

#[tokio::test]
async fn gives_the_orchestrator_the_projects_mentioned_with_at_after_the_agents() {
    let (env, script) = (Env::new(), Script::default());
    let agent = env.launch_default().await;
    for (name, prefixes) in [
        ("shop.api", vec!["SHOP".to_owned(), "API".to_owned()]),
        ("libre", Vec::new()),
    ] {
        let repo = RepoRecord {
            name: name.into(),
            path: format!("/repos/{name}"),
            ticket_prefixes: prefixes,
            base_branch: None,
        };
        env.store.save_repo(&repo).expect("repo");
    }
    let orchestrator = orchestrator(&env, &script);
    let projects = ["shop.api", "ghost", "libre", "shop.api"].map(str::to_owned).to_vec();
    let blocks = "Projects mentioned:\n- shop.api: /repos/shop.api, ticket prefixes SHOP, API\n- libre: /repos/libre, no ticket prefix";
    assert_eq!(
        orchestrator
            .with_mentions("Go", std::slice::from_ref(&agent.id), &projects)
            .expect("both"),
        format!(
            "Go\n\nAgents mentioned:\n- PROJ-224 (Relances par e-mail): agentId {}, step Qualification, status working\n\n{blocks}",
            agent.id
        )
    );
    assert_eq!(
        orchestrator
            .with_mentions("Go", &[], &["ghost".to_owned()])
            .expect("unknown"),
        "Go"
    );
    orchestrator.chat(None, "Go".to_owned(), Vec::new(), projects).await;
    assert_eq!(script.runs()[0].prompt, format!("Go\n\n{blocks}"));
}

#[tokio::test]
async fn starts_a_fresh_session_after_a_reset_and_hides_the_old_thread() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    let mut events = env.service.subscribe();
    orchestrator
        .chat(None, "Avant".to_owned(), Vec::new(), Vec::new())
        .await;
    env.clock.advance_minutes(1);
    orchestrator.reset().expect("reset");
    env.clock.advance_minutes(1);
    assert!(orchestrator.conversation(&None).expect("conversation").is_empty());
    orchestrator
        .chat(None, "Après".to_owned(), Vec::new(), Vec::new())
        .await;
    let run = script.runs().remove(1);
    assert_eq!(
        (run.prompt.as_str(), run.resume_id, run.scope),
        ("Après", None, RunScope::Thread(None))
    );
    assert_eq!(orchestrator.conversation(&None).expect("conversation").len(), 1);
    // The older messages stay in the registry.
    assert_eq!(env.messages().len(), 2);
    let mut has_reset = false;
    while let Ok(event) = events.try_recv() {
        has_reset |= matches!(event, Event::Reset);
    }
    assert!(has_reset);
}

#[tokio::test]
async fn refuses_to_reset_while_it_is_thinking_and_tells_the_clients_when_it_starts_and_stops() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let mut told_busy = told(&env, |activity| activity.is_busy);
    let thinking = tokio::spawn(orchestrator.chat(None, "Longue demande".to_owned(), Vec::new(), Vec::new()));
    assert!(orchestrator.is_busy());
    let Err(Error::Refusal(message)) = orchestrator.reset() else {
        panic!("reset accepted while busy");
    };
    assert_eq!(message, "l'orchestrateur réfléchit encore : réessaie après sa réponse");
    script.release(1);
    thinking.await.expect("join");
    assert!(!orchestrator.is_busy());
    assert_eq!(told_busy(), [true, false]);
}

#[tokio::test]
async fn runs_one_task_at_a_time() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let first = tokio::spawn(orchestrator.chat(None, "un".to_owned(), Vec::new(), Vec::new()));
    let second = tokio::spawn(orchestrator.chat(None, "deux".to_owned(), Vec::new(), Vec::new()));
    settle().await;
    assert_eq!(script.runs().len(), 1);
    script.release(2);
    first.await.expect("first");
    second.await.expect("second");
    assert_eq!(prompts(&script), ["un", "deux"]);
}

#[tokio::test]
async fn keeps_the_order_messages_were_sent_in_whatever_order_their_tasks_start_in() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    let first = orchestrator.chat(None, "un".to_owned(), Vec::new(), Vec::new());
    let second = orchestrator.chat(None, "deux".to_owned(), Vec::new(), Vec::new());
    let second = tokio::spawn(second);
    settle().await;
    assert!(script.runs().is_empty());
    first.await;
    second.await.expect("second");
    assert_eq!(prompts(&script), ["un", "deux"]);
}

#[tokio::test]
async fn runs_messages_sent_during_a_run_once_each_in_order() {
    let (env, script) = (Env::new(), Script::gated());
    for session_id in ["orch-1", "orch-2", "orch-3"] {
        script.answer(said("Fait.", session_id));
    }
    let orchestrator = orchestrator(&env, &script);
    let sent: Vec<_> = ["un", "deux", "trois"]
        .into_iter()
        .map(|text| post(&env, &orchestrator, text))
        .collect();
    for started in 1..=3 {
        settle().await;
        assert_eq!(script.runs().len(), started);
        script.release(1);
    }
    for run in sent {
        run.await.expect("run");
    }
    let runs: Vec<(String, Option<String>)> = script
        .runs()
        .into_iter()
        .map(|run| (run.prompt, run.resume_id))
        .collect();
    let expected = [("un", None), ("deux", Some("orch-1")), ("trois", Some("orch-2"))]
        .map(|(prompt, resume_id)| (prompt.to_owned(), resume_id.map(str::to_owned)));
    assert_eq!(runs, expected);
}

#[tokio::test]
async fn interleaves_anomalies_in_arrival_order_and_runs_validations_apart() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    orchestrator.listen();
    let dying = env.launch_default().await;
    let dying_session = env.terminals.last();
    let validated = env
        .launch(CreateAgentInput {
            ticket_ref: "PROJ-225".to_owned(),
            ..env.launch_input()
        })
        .await;

    post(&env, &orchestrator, "un");
    settle().await;
    dying_session.exit(Some(1));
    settle().await;
    post(&env, &orchestrator, "deux");
    let (service, agent_id, input) = (
        env.service.clone(),
        validated.id.clone(),
        env.fields_for("qualification", &[]),
    );
    let closing = tokio::spawn(async move { service.complete_step(&agent_id, input).await });
    settle().await;
    // The validation does not wait: an agent does.
    assert_eq!(script.runs().len(), 2);
    let validation = script.runs().remove(1);
    assert!(
        validation.prompt.starts_with("Validation requested:"),
        "{}",
        validation.prompt
    );
    assert_eq!(validation.resume_id, None);
    assert_eq!(validation.scope, RunScope::Approval);

    env.service.warn_master("Un avertissement.", None).expect("warning");
    env.launch(CreateAgentInput {
        ticket_ref: "PROJ-226".to_owned(),
        mr_url: Some("https://github.com/acme/shop/pull/7".to_owned()),
        ..env.launch_input()
    })
    .await;
    assert!(
        env.messages()
            .iter()
            .any(|message| message.kind == MessageKind::MergeRequest)
    );
    script.release(4);
    closing.await.expect("join").expect("reply");
    settle().await;

    let runs = script.runs();
    assert_eq!(runs.len(), 4);
    assert_eq!((runs[0].prompt.as_str(), runs[0].resume_id.as_deref()), ("un", None));
    assert!(
        runs[2]
            .prompt
            .starts_with(&format!("Anomaly: the agent {} working on PROJ-224", dying.id)),
        "{}",
        runs[2].prompt
    );
    assert_eq!(runs[2].resume_id, None);
    assert_eq!(runs[3].resume_id.as_deref(), Some("orch-1"));
    assert!(
        runs[3].prompt.ends_with("\n- Un avertissement.\n\ndeux"),
        "{}",
        runs[3].prompt
    );
    let mine: Vec<String> = env
        .messages()
        .into_iter()
        .filter(|message| message.role == MessageRole::User)
        .map(|message| message.text)
        .collect();
    assert_eq!(mine, ["un", "deux"]);
    assert!(!orchestrator.is_busy());
}

#[tokio::test]
async fn recaps_earlier_replies_for_a_queued_message_in_a_fresh_session() {
    let (env, script) = (Env::new(), Script::gated());
    script.answer(said("Réponse à zéro.", "orch-1"));
    // Past the limit: the session is rotated before the next message runs.
    script.answer(ClaudeResult {
        text: "Réponse à un.".to_owned(),
        ..with_context(env.config.orchestrator_max_context_tokens + 1)
    });
    let orchestrator = orchestrator(&env, &script);
    let first = post(&env, &orchestrator, "zéro");
    script.release(1);
    first.await.expect("first");
    orchestrator.rotate_sessions().expect("rotate");
    let sent: Vec<_> = ["un", "deux", "trois"]
        .into_iter()
        .map(|text| post(&env, &orchestrator, text))
        .collect();
    settle().await;
    env.clock.advance_ms(10);
    script.release(3);
    for run in sent {
        run.await.expect("run");
    }
    let run = script.runs().remove(2);
    assert_eq!(run.resume_id, None);
    assert!(
        run.prompt.ends_with(
            "Master: zéro\nYou: Réponse à zéro.\nMaster: un\nYou: Réponse à un.\n\nMessage of the master:\ndeux"
        ),
        "{}",
        run.prompt
    );
}

/// Gives, each time it is called, the values the clients saw `read` take since, in order.
fn told<T: Clone + Default + PartialEq>(env: &Env, read: impl Fn(ThreadActivity) -> T) -> impl FnMut() -> Vec<T> {
    let mut events = env.service.subscribe();
    let mut last = T::default();
    move || {
        std::iter::from_fn(|| events.try_recv().ok())
            .filter_map(|event| match event {
                Event::Activity(activity) if activity.channel_id.is_none() => Some(read(activity)),
                _ => None,
            })
            .filter(|value| std::mem::replace(&mut last, value.clone()) != *value)
            .collect()
    }
}

#[tokio::test]
async fn marks_a_message_queued_until_its_run_starts() {
    let (env, script) = (Env::new(), Script::gated());
    script.fail("claude -p a échoué (code 1) : not logged in");
    let orchestrator = orchestrator(&env, &script);
    let mut told_queued = told(&env, |activity| activity.queued_message_ids);
    let anomaly = env.launch_default().await;
    let first = tokio::spawn(orchestrator.handle_anomaly(Anomaly::Threshold { agent_id: anomaly.id }));
    let second = post(&env, &orchestrator, "deux");
    let second_id = env.last_message().id;
    let third = post(&env, &orchestrator, "trois");
    let third_id = env.last_message().id;
    settle().await;
    assert_eq!(orchestrator.queued_message_ids(), [second_id.clone(), third_id.clone()]);
    assert_eq!(
        told_queued(),
        [vec![second_id.clone()], vec![second_id, third_id.clone()]]
    );

    // The run ahead fails: the next message starts all the same, and only then.
    script.release(1);
    first.await.expect("first");
    settle().await;
    assert_eq!(script.runs().len(), 2);
    assert_eq!(orchestrator.queued_message_ids(), std::slice::from_ref(&third_id));
    assert_eq!(told_queued(), [vec![third_id]]);

    script.release(2);
    second.await.expect("second");
    third.await.expect("third");
    assert!(orchestrator.queued_message_ids().is_empty());
    assert_eq!(told_queued(), [Vec::<String>::new()]);
}

#[tokio::test]
async fn never_marks_a_message_that_runs_at_once_as_queued() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    let mut told_queued = told(&env, |activity| activity.queued_message_ids);
    post(&env, &orchestrator, "un").await.expect("first");
    // The queue held a run before: it has ended, nothing is ahead.
    post(&env, &orchestrator, "deux").await.expect("second");
    assert!(told_queued().is_empty());
}

#[tokio::test]
async fn warns_the_master_when_a_run_fails_instead_of_crashing() {
    let (env, script) = (Env::new(), Script::default());
    script.fail("claude -p a échoué (code 1) : not logged in");
    let orchestrator = orchestrator(&env, &script);
    orchestrator
        .chat(None, "Bonjour".to_owned(), Vec::new(), Vec::new())
        .await;
    assert_eq!(
        texts(&env),
        ["Je n'ai pas pu aller au bout : claude -p a échoué (code 1) : not logged in"]
    );
    assert_eq!(env.notifier.sent().len(), 1);
    assert!(!orchestrator.is_busy());
}

#[tokio::test]
async fn describes_a_threshold_anomaly_with_what_it_may_do_in_a_one_shot_run() {
    let (env, script) = (Env::new(), Script::default());
    let agent = env.launch_default().await;
    let orchestrator = orchestrator(&env, &script);
    orchestrator
        .chat(None, "Bonjour".to_owned(), Vec::new(), Vec::new())
        .await;
    env.clock.advance_minutes(31);
    orchestrator
        .handle_anomaly(Anomaly::Threshold {
            agent_id: agent.id.clone(),
        })
        .await;
    let run = script.runs().remove(1);
    // Never in the chat session: the anomaly is a run of its own.
    assert_eq!(run.resume_id, None);
    let threshold = env.catalogue()["qualification"].threshold_minutes;
    assert!(run.prompt.starts_with(&format!(
        "Anomaly: the agent {} working on PROJ-224 (Relances par e-mail) has been in the step Qualification for 31 min, past the threshold of {threshold} min.\nSession open: yes.",
        agent.id
    )));
    assert!(run.prompt.ends_with("Do nothing else."));
}

#[tokio::test]
async fn sends_the_orchestrator_to_the_screen_of_an_idle_session_before_it_acts() {
    let (env, script) = (Env::new(), Script::default());
    let agent = env.launch_default().await;
    let prompt = orchestrator(&env, &script)
        .describe_anomaly(&Anomaly::Idle {
            agent_id: agent.id.clone(),
        })
        .expect("prompt");
    assert!(prompt.contains("waits for input during the step Qualification"));
    assert!(prompt.contains("Read its screen first with read_agent_terminal"));
}

#[tokio::test]
async fn describes_a_dead_session_with_its_exit_code() {
    let (env, script) = (Env::new(), Script::default());
    let agent = env.launch_default().await;
    env.service.close(&agent.id).expect("close");
    let orchestrator = orchestrator(&env, &script);
    let died = |exit_code| Anomaly::SessionDied {
        agent_id: agent.id.clone(),
        exit_code,
    };
    let prompt = orchestrator.describe_anomaly(&died(Some(137))).expect("prompt");
    assert!(prompt.contains("lost its session (exit code 137) during the step Qualification.\nSession open: no."));
    assert!(
        orchestrator
            .describe_anomaly(&died(None))
            .expect("prompt")
            .contains("(exit code unknown)")
    );
}

#[tokio::test]
async fn moves_the_chat_to_a_fresh_session_once_its_context_has_grown_too_large_with_the_last_exchanges() {
    let (env, script) = (Env::new(), Script::default());
    script.answer(with_context(env.config.orchestrator_max_context_tokens + 1));
    let orchestrator = orchestrator(&env, &script);
    let say = |text: &str| {
        env.clock.advance_ms(10);
        env.store
            .add_message(MessageRole::User, text, None, MessageExtras::default())
            .expect("message");
        orchestrator.chat(None, text.to_owned(), Vec::new(), Vec::new())
    };
    say("Lance PROJ-1").await;
    say("Et maintenant ?").await;
    let rotated = script.runs().remove(1);
    assert_eq!(rotated.resume_id, None);
    assert!(
        rotated
            .prompt
            .starts_with("Last exchanges of this conversation, taken over in a new session.")
    );
    assert!(
        rotated
            .prompt
            .contains("Master: Lance PROJ-1\nYou: Réponse.\n\nMessage of the master:\nEt maintenant ?")
    );
    // What the run cost is kept, and its context size is the tokens of one turn.
    assert_eq!(
        env.store.get_value(CONTEXT_TOKENS_KEY).expect("value").as_deref(),
        Some("0")
    );
}

#[tokio::test]
async fn opens_a_fresh_chat_session_after_a_daemon_restart_the_thread_kept() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    orchestrator
        .chat(None, "Avant le redémarrage".to_owned(), Vec::new(), Vec::new())
        .await;
    orchestrator.rotate_sessions().expect("rotate");
    orchestrator
        .chat(None, "Après".to_owned(), Vec::new(), Vec::new())
        .await;
    assert_eq!(script.runs()[1].resume_id, None);
    assert_eq!(orchestrator.conversation(&None).expect("conversation").len(), 2);
    // The session that answered is the one resumed from then on.
    orchestrator
        .chat(None, "Encore".to_owned(), Vec::new(), Vec::new())
        .await;
    assert_eq!(script.runs()[2].resume_id.as_deref(), Some("orch-1"));
}

#[tokio::test]
async fn decides_on_a_qualification_in_a_run_of_its_own_from_the_fields_the_agent_handed_over() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    orchestrator.listen();
    let agent = env.launch_default().await;
    let (service, agent_id, input) = (
        env.service.clone(),
        agent.id.clone(),
        env.fields_for("qualification", &[("size", "petit")]),
    );
    let closing = tokio::spawn(async move { service.complete_step(&agent_id, input).await });
    settle().await;
    let prompt = script.runs().remove(0).prompt;
    assert!(prompt.starts_with(&format!(
        "Validation requested: the agent {} on PROJ-224 (Relances par e-mail) hands in its step Qualification.\nNote of the master at launch: délai de 7 jours\nFields handed in:\n- need: need de qualification",
        agent.id
    )));
    assert!(prompt.contains("- size: petit"));
    assert!(prompt.contains("Steps that remain: plan, implementation, tests, review, correction, ship."));

    // The model decides through its tool while its run is still going.
    let remaining = planned(&["implementation", "tests", "review", "correction", "ship"]);
    env.service
        .approve_step(&agent.id, "Plan retiré : petit.", Some(&remaining))
        .expect("approve");
    script.release(1);
    closing.await.expect("join").expect("reply");
    settle().await;
    assert_eq!(env.agent(&agent.id).step_id, "implementation");
    let decisions = env
        .messages()
        .into_iter()
        .filter(|message| message.kind == MessageKind::Decision)
        .count();
    assert_eq!(decisions, 1);
}

#[tokio::test]
async fn keeps_the_workflow_when_its_run_ends_without_a_decision() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    orchestrator.listen();
    let agent = env.launch_default().await;
    env.close_step(&agent.id).await;
    assert_eq!(env.agent(&agent.id).step_id, "plan");
    assert!(texts(&env).contains(&"Orchestrateur sans décision : étape validée, parcours inchangé.".to_owned()));
}

#[tokio::test]
async fn is_woken_by_a_session_that_dies() {
    let (env, script) = (Env::new(), Script::default());
    orchestrator(&env, &script).listen();
    let agent = env.launch_default().await;
    env.terminals.last().exit(Some(1));
    settle().await;
    assert!(
        script.runs()[0]
            .prompt
            .contains(&format!("the agent {} working on PROJ-224", agent.id))
    );
}

#[test]
fn reads_the_result_of_a_headless_run() {
    let stdout = r#"{"result":"Lancé.","session_id":"s1","is_error":false,"num_turns":3,"duration_ms":1200,"usage":{"input_tokens":10,"output_tokens":4,"cache_read_input_tokens":300,"cache_creation_input_tokens":20},"extra":true}"#;
    let result = parse_claude_output(stdout, true).expect("result");
    assert_eq!(
        (result.text.as_str(), result.session_id.as_deref(), result.is_error),
        ("Lancé.", Some("s1"), false)
    );
    assert_eq!(
        result.usage,
        Some(StepUsage {
            input_tokens: 10,
            output_tokens: 4,
            cache_read_tokens: 300,
            cache_write_tokens: 20
        })
    );
    assert_eq!((result.turns, result.duration_ms), (Some(3), Some(1200)));
}

/// What a run prints: each step is a text, or `tool:<name>`, and the last text is its result.
fn printed(steps: &[&str], result: &str) -> String {
    let lines = steps.iter().map(|step| {
        let block = match step.strip_prefix("tool:") {
            Some(name) => serde_json::json!({ "type": "tool_use", "id": "t", "name": name, "input": {} }),
            None => serde_json::json!({ "type": "text", "text": step }),
        };
        serde_json::json!({ "type": "assistant", "message": { "content": [block] }, "parent_tool_use_id": null })
    });
    let end = serde_json::json!({ "type": "result", "result": result, "session_id": "s1", "is_error": false });
    let lines: Vec<String> = lines.chain([end]).map(|line| line.to_string()).collect();
    lines.join("\n") + "\n"
}

#[test]
fn keeps_an_answer_written_before_the_last_tool_call() {
    let digest = format!(
        "Trois tickets attendent. {}",
        "Le premier bloque la livraison. ".repeat(10)
    );
    let digest = digest.trim();
    let offered = "mcp__atlas__suggest_replies";
    let answer = |steps: &[&str], result: &str| {
        let steps: Vec<&str> = steps.iter().copied().chain([result]).collect();
        parse_claude_output(&printed(&steps, result), true)
            .expect("result")
            .text
    };
    let offer = format!("tool:{offered}");
    assert_eq!(
        answer(&[digest, &offer], "Le résumé est ci-dessus."),
        format!("{digest}\n\nLe résumé est ci-dessus.")
    );
    assert_eq!(
        answer(&["Deux tickets attendent.", &offer], "-"),
        "Deux tickets attendent."
    );
    assert_eq!(
        answer(&[digest, "tool:mcp__atlas__save_task"], "Voilà."),
        format!("{digest}\n\nVoilà.")
    );
    // A word on what the session is about to do is not an answer.
    assert_eq!(answer(&["Je regarde.", "tool:Read"], "Rien de neuf."), "Rien de neuf.");
    assert_eq!(answer(&[digest, "tool:mcp__atlas__launch_agent"], "-"), "-");
}

#[test]
fn reads_no_result_in_a_run_cut_before_its_end() {
    let whole = printed(&["Je regarde."], "Fini.");
    let cut = whole.lines().next().expect("line");
    assert_eq!(parse_claude_output(cut, false), None);
}

#[test]
fn takes_the_exit_code_for_the_outcome_when_the_run_does_not_say() {
    assert!(parse_claude_output("{}", false).expect("result").is_error);
    assert!(!parse_claude_output("{}", true).expect("result").is_error);
    assert_eq!(parse_claude_output("Error: not logged in", false), None);
}

#[cfg(unix)]
#[tokio::test]
async fn gives_up_a_run_that_never_answers() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().expect("home");
    let command = home.path().join("claude");
    std::fs::write(&command, "#!/bin/sh\nsleep 30\n").expect("script");
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let config = AtlasConfig {
        claude_command: command.to_string_lossy().into_owned(),
        orchestrator_timeout_seconds: 1,
        ..AtlasConfig::default()
    };
    let runner = create_claude_runner(
        &config,
        home.path(),
        runner_link(),
        &LiveCatalogue::load(home.path()).expect("catalogue"),
    )
    .expect("runner");
    let outcome = runner(main_run("bonjour")).await;
    assert_eq!(
        outcome.expect_err("timeout"),
        "claude -p n'a pas répondu en 1 s (orchestratorTimeoutSeconds)"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn describes_to_the_orchestrator_the_bricks_as_the_master_last_edited_them() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().expect("home");
    let command = home.path().join("claude");
    std::fs::write(&command, "#!/bin/sh\nexit 1\n").expect("script");
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let config = AtlasConfig {
        claude_command: command.to_string_lossy().into_owned(),
        ..AtlasConfig::default()
    };
    let catalogue = LiveCatalogue::load(home.path()).expect("catalogue");
    let runner = create_claude_runner(&config, home.path(), runner_link(), &catalogue).expect("runner");
    let prompt = || std::fs::read_to_string(home.path().join("orchestrator/main/system-prompt.md")).expect("prompt");
    let _ = runner(main_run("bonjour")).await;
    assert!(prompt().contains("Understands the need, writes the code"));

    let brick = home.path().join("bricks/implementation.yml");
    let source = std::fs::read_to_string(&brick).expect("brick");
    std::fs::write(
        &brick,
        source.replace("Understands the need, writes the code", "Écrit le code demandé"),
    )
    .expect("edit");
    catalogue.refresh();
    let _ = runner(main_run("bonjour")).await;
    assert!(prompt().contains("Écrit le code demandé"));
    // The same file tells the orchestrator which language to speak: it follows the one the master picks.
    assert!(prompt().contains("The master reads French."));
    crate::language::speak(crate::language::Language::En);
    let _ = runner(main_run("hello")).await;
    assert!(prompt().contains("The master reads English."));
}

#[tokio::test]
async fn opens_a_fresh_chat_session_when_the_one_it_resumes_fails() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    orchestrator
        .chat(None, "Bonjour".to_owned(), Vec::new(), Vec::new())
        .await;
    script.fail("No conversation found with session ID: orch-1");
    orchestrator
        .chat(None, "Tu es là ?".to_owned(), Vec::new(), Vec::new())
        .await;
    orchestrator
        .chat(None, "Et maintenant ?".to_owned(), Vec::new(), Vec::new())
        .await;
    let runs = script.runs();
    assert_eq!(runs[1].resume_id.as_deref(), Some("orch-1"));
    assert_eq!(runs[2].resume_id, None);
}

#[tokio::test]
async fn keeps_the_context_size_of_a_resumed_session_that_does_not_tell_it() {
    let (env, script) = (Env::new(), Script::default());
    script.answer(with_context(1000));
    script.answer(ClaudeResult {
        is_error: true,
        ..said("", "orch-1")
    });
    let orchestrator = orchestrator(&env, &script);
    orchestrator
        .chat(None, "Bonjour".to_owned(), Vec::new(), Vec::new())
        .await;
    orchestrator
        .chat(None, "Encore".to_owned(), Vec::new(), Vec::new())
        .await;
    assert_eq!(
        env.store.get_value(CONTEXT_TOKENS_KEY).expect("value").as_deref(),
        Some("1000")
    );
}

#[tokio::test]
async fn recaps_only_what_came_before_the_message_it_answers() {
    let (env, script) = (Env::new(), Script::default());
    script.answer(with_context(env.config.orchestrator_max_context_tokens + 1));
    let orchestrator = orchestrator(&env, &script);
    let store = |role, text: &str| {
        env.clock.advance_ms(10);
        env.store
            .add_message(role, text, None, MessageExtras::default())
            .expect("message");
    };
    store(MessageRole::User, "Lance PROJ-1");
    orchestrator
        .chat(None, "Lance PROJ-1".to_owned(), Vec::new(), Vec::new())
        .await;
    store(MessageRole::User, "Diffuse ceci");
    store(MessageRole::Assistant, "Aucun agent actif à qui diffuser.");
    orchestrator
        .chat(None, "Diffuse ceci".to_owned(), Vec::new(), Vec::new())
        .await;
    let rotated = script.runs().remove(1);
    assert!(
        rotated
            .prompt
            .ends_with("Master: Lance PROJ-1\nYou: Réponse.\n\nMessage of the master:\nDiffuse ceci"),
        "{}",
        rotated.prompt
    );
}

fn stop_current(orchestrator: &Orchestrator) {
    let run_id = orchestrator.stoppable_run_id().expect("a run to stop");
    orchestrator.stop_run(&run_id).expect("stop");
}

#[tokio::test]
async fn stops_the_current_run_then_starts_the_next_message_and_stays_usable() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let first = post(&env, &orchestrator, "un");
    let second = post(&env, &orchestrator, "deux");
    settle().await;
    let first_run = orchestrator.stoppable_run_id().expect("first run");

    stop_current(&orchestrator);
    first.await.expect("first");
    settle().await;
    assert_eq!(script.dropped(), ["un"]);
    // As if it had never been sent.
    assert_eq!(texts(&env), ["deux"]);
    assert!(
        env.messages()
            .iter()
            .all(|message| message.kind != MessageKind::OrchestratorError)
    );
    // The next message runs in a fresh session that knows nothing of the stopped request.
    let next = script.runs().remove(1);
    assert_eq!(next.resume_id, None);
    assert!(next.prompt.ends_with("deux"), "{}", next.prompt);
    assert!(!next.prompt.contains("un\n"), "{}", next.prompt);
    assert_ne!(orchestrator.stoppable_run_id(), Some(first_run));

    script.release(2);
    second.await.expect("second");
    assert!(!orchestrator.is_busy());
    assert_eq!(orchestrator.stoppable_run_id(), None);
    post(&env, &orchestrator, "trois").await.expect("third");
    assert_eq!(script.runs()[2].resume_id.as_deref(), Some("orch-1"));
}

#[tokio::test]
async fn refuses_to_stop_a_run_that_has_ended_and_leaves_the_current_one_alone() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let first = post(&env, &orchestrator, "un");
    let second = post(&env, &orchestrator, "deux");
    settle().await;
    let ended = orchestrator.stoppable_run_id().expect("first run");
    script.release(1);
    first.await.expect("first");
    settle().await;

    for stale in [ended.as_str(), "unknown"] {
        let Err(Error::Refusal(message)) = orchestrator.stop_run(stale) else {
            panic!("stop of {stale} accepted");
        };
        assert_eq!(message, "cette requête est déjà terminée");
    }
    script.release(1);
    second.await.expect("second");
    assert!(script.dropped().is_empty());
    assert!(!texts(&env).contains(&"Requête arrêtée avant toute action.".to_owned()));
}

#[tokio::test]
async fn tells_the_clients_which_run_may_be_stopped() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let mut told = told(&env, |activity| activity.stoppable_run_id);
    let first = post(&env, &orchestrator, "un");
    settle().await;
    let run_id = orchestrator.stoppable_run_id();
    assert_eq!(told(), std::slice::from_ref(&run_id));
    stop_current(&orchestrator);
    first.await.expect("first");
    assert_eq!(told(), [None]);
}

#[tokio::test]
async fn never_stops_a_validation_nor_approves_its_step() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    orchestrator.listen();
    let agent = env.launch_default().await;
    let (service, agent_id, input) = (
        env.service.clone(),
        agent.id.clone(),
        env.fields_for("qualification", &[]),
    );
    let closing = tokio::spawn(async move { service.complete_step(&agent_id, input).await });
    settle().await;
    // A validation alone is nothing the master may stop.
    assert!(orchestrator.is_busy());
    assert_eq!(orchestrator.stoppable_run_id(), None);

    let chat = post(&env, &orchestrator, "un");
    settle().await;
    stop_current(&orchestrator);
    chat.await.expect("chat");
    settle().await;
    assert_eq!(script.dropped(), ["un"]);
    assert_eq!(env.agent(&agent.id).step_id, "qualification");
    assert!(orchestrator.is_busy());

    script.release(1);
    closing.await.expect("join").expect("reply");
    settle().await;
    assert!(!orchestrator.is_busy());
}

#[tokio::test]
async fn stops_the_analysis_of_an_anomaly_without_losing_the_chat_session() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let agent = env.launch_default().await;
    script.release(1);
    post(&env, &orchestrator, "un").await.expect("chat");
    let anomaly = tokio::spawn(orchestrator.handle_anomaly(Anomaly::Threshold {
        agent_id: agent.id.clone(),
    }));
    settle().await;
    stop_current(&orchestrator);
    anomaly.await.expect("anomaly");
    let told = env.last_message();
    assert_eq!(
        told.text,
        "Analyse de l'anomalie de PROJ-224 arrêtée avant toute action."
    );
    assert_eq!(told.agent_id, Some(agent.id));
    assert_eq!(told.actions, [MessageAction::Session]);
    assert!(
        env.messages()
            .iter()
            .all(|message| message.kind != MessageKind::OrchestratorError)
    );
    script.release(1);
    post(&env, &orchestrator, "deux").await.expect("chat");
    assert_eq!(script.runs()[2].resume_id.as_deref(), Some("orch-1"));
}

#[cfg(unix)]
#[tokio::test]
async fn kills_the_whole_process_tree_of_a_stopped_run() {
    use std::os::unix::fs::PermissionsExt;

    let env = Env::new();
    let home = tempfile::tempdir().expect("home");
    let command = home.path().join("claude");
    let pid_file = home.path().join("child.pid");
    let script = format!(
        "#!/bin/sh\nsleep 30 &\necho $! > '{0}.tmp'\nmv '{0}.tmp' '{0}'\nwait\n",
        pid_file.display()
    );
    std::fs::write(&command, script).expect("script");
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let config = AtlasConfig {
        claude_command: command.to_string_lossy().into_owned(),
        ..AtlasConfig::default()
    };
    let catalogue = LiveCatalogue::load(home.path()).expect("catalogue");
    let runner = create_claude_runner(&config, home.path(), runner_link(), &catalogue).expect("runner");
    let orchestrator = Orchestrator::new(
        env.store.clone(),
        env.service.clone(),
        runner,
        &config,
        env.clock.clock(),
    );
    let run = post(&env, &orchestrator, "un");

    wait_until("the child started", || pid_file.exists()).await;
    let pid = std::fs::read_to_string(&pid_file).expect("pid").trim().to_owned();
    let is_alive = || {
        std::process::Command::new("kill")
            .args(["-0", &pid])
            .stderr(Stdio::null())
            .status()
            .expect("kill")
            .success()
    };
    assert!(is_alive());
    stop_current(&orchestrator);
    run.await.expect("run");
    wait_until("the child died", || !is_alive()).await;
}

/// Polls in real time, for what a process of its own does.
#[cfg(unix)]
async fn wait_until(what: &str, is_done: impl Fn() -> bool) {
    for _ in 0..500 {
        if is_done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never happened: {what}");
}

#[cfg(unix)]
#[tokio::test]
async fn hands_each_thread_its_own_way_to_the_tools() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().expect("home");
    let command = home.path().join("claude");
    // Answers with the content of the file given to --mcp-config.
    std::fs::write(
        &command,
        "#!/bin/sh\nwhile [ \"$1\" != --mcp-config ]; do shift; done\nprintf '{\"result\":\"%s\"}' \"$(grep -o 'mcp/orchestrator[a-z/]*' \"$2\")\"\n",
    )
    .expect("script");
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let config = AtlasConfig {
        claude_command: command.to_string_lossy().into_owned(),
        ..AtlasConfig::default()
    };
    let catalogue = LiveCatalogue::load(home.path()).expect("catalogue");
    let runner = create_claude_runner(&config, home.path(), runner_link(), &catalogue).expect("runner");
    for (scope, path) in [
        (RunScope::Thread(None), "mcp/orchestrator/queue"),
        (
            RunScope::Thread(Some("panier".to_owned())),
            "mcp/orchestrator/channel/panier",
        ),
        (RunScope::Approval, "mcp/orchestrator"),
    ] {
        let run = ClaudeRun {
            scope,
            ..main_run("bonjour")
        };
        assert_eq!(runner(run).await.expect("result").text, path);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn reads_a_text_of_others_without_any_tool() {
    use std::os::unix::fs::PermissionsExt;

    let home = tempfile::tempdir().expect("home");
    let command = home.path().join("claude");
    std::fs::write(
        &command,
        "#!/bin/sh\nall=\nfor argument in \"$@\"; do all=\"$all<$argument>\"; done\nprintf '{\"result\":\"%s\"}' \"$all\"\n",
    )
    .expect("script");
    std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let config = AtlasConfig {
        claude_command: command.to_string_lossy().into_owned(),
        ..AtlasConfig::default()
    };
    let catalogue = LiveCatalogue::load(home.path()).expect("catalogue");
    let runner = create_claude_runner(&config, home.path(), runner_link(), &catalogue).expect("runner");
    let run = ClaudeRun {
        scope: RunScope::Digest,
        ..main_run("un ticket")
    };
    let arguments = runner(run).await.expect("result").text;
    assert!(arguments.contains("<--tools><><--strict-mcp-config>"), "{arguments}");
    assert!(!arguments.contains("<--mcp-config>"), "{arguments}");
}

#[tokio::test]
async fn keeps_the_digest_of_a_ticket_and_says_nothing_in_the_thread_when_it_fails() {
    let (env, script) = (Env::new(), Script::default());
    script.answer(said("Je ne sais pas.", "digest-1"));
    script.answer(said(
        r#"{"title":"Corriger le total","summary":"Il ignore la remise."}"#,
        "digest-2",
    ));
    let orchestrator = orchestrator(&env, &script);
    let mut task = {
        let view = env.service.write_task("Total faux").expect("task");
        env.store.require_task(&view.id).expect("task")
    };
    task.content.is_raw = true;
    env.store.save_task(&task).expect("save");
    for title in ["Total faux", "Corriger le total"] {
        orchestrator
            .handle_errand(Errand::Digest {
                task_id: task.id.clone(),
            })
            .await;
        assert_eq!(env.service.task_views().expect("tasks")[0].title, title);
    }
    assert!(texts(&env).is_empty());
    assert!(script.runs().iter().all(|run| run.scope == RunScope::Digest));
}

/// Calls a tool of the orchestrator, as the run whose actions are `actions` does.
async fn use_tool(
    env: &Env,
    orchestrator: &Orchestrator,
    actions: Option<RunActions>,
    tool: &str,
    arguments: serde_json::Value,
) {
    let server = McpServer::Orchestrator(Hands {
        service: env.service.clone(),
        store: env.store.clone(),
        orchestrator: orchestrator.clone(),
        thread: None,
        actions,
    });
    let call = serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments },
    });
    server.handle(call).await.expect("answer");
}

#[tokio::test]
async fn says_what_a_stopped_run_had_already_done_and_keeps_it() {
    for (language, expected) in [
        (
            Language::Fr,
            "Déjà fait avant l'arrêt :\n\n- Avertissement posté dans le fil\n- Agent PROJ-224 arrêté",
        ),
        (
            Language::En,
            "Already done before the stop:\n\n- Warning posted in the thread\n- Agent PROJ-224 stopped",
        ),
    ] {
        crate::language::speak(language);
        let (env, script) = (Env::new(), Script::gated());
        let orchestrator = orchestrator(&env, &script);
        let agent = env.launch_default().await;
        let run = post(&env, &orchestrator, "un");
        settle().await;
        let actions = orchestrator.main_run_actions();
        let warning = serde_json::json!({ "text": "Attention." });
        use_tool(&env, &orchestrator, actions.clone(), "notify_master", warning.clone()).await;
        // Neither a tool that only reads, nor one that fails, nor a validation's is its doing.
        use_tool(
            &env,
            &orchestrator,
            actions.clone(),
            "list_agents",
            serde_json::json!({}),
        )
        .await;
        use_tool(
            &env,
            &orchestrator,
            actions.clone(),
            "archive_agent",
            serde_json::json!({ "agentId": "ghost" }),
        )
        .await;
        use_tool(
            &env,
            &orchestrator,
            None,
            "create_channel",
            serde_json::json!({ "title": "Panier" }),
        )
        .await;
        let stop = serde_json::json!({ "agentId": agent.id, "reason": "Demandé." });
        use_tool(&env, &orchestrator, actions.clone(), "stop_agent", stop).await;

        stop_current(&orchestrator);
        assert!(orchestrator.main_run_actions().is_none());
        run.await.expect("run");
        assert_eq!(env.last_message().text, expected);
        assert!(texts(&env).contains(&"Attention.".to_owned()));
        assert!(!texts(&env).contains(&"un".to_owned()));
        assert!(
            env.messages()
                .iter()
                .all(|message| message.kind != MessageKind::OrchestratorError)
        );
    }
}

#[tokio::test]
async fn withdraws_a_queued_message_whose_run_never_starts_the_others_keeping_their_order() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let first = post(&env, &orchestrator, "un");
    env.clock.advance_ms(10);
    env.store
        .add_message(MessageRole::User, "deux", None, MessageExtras::default())
        .expect("message");
    let second_id = env.last_message().id;
    // What came with the message, such as the notice of a broadcast nobody received.
    env.store
        .add_message(
            MessageRole::Assistant,
            "Aucun agent actif.",
            None,
            MessageExtras::default(),
        )
        .expect("notice");
    let second = tokio::spawn(orchestrator.chat(None, "deux".to_owned(), Vec::new(), Vec::new()));
    let third = post(&env, &orchestrator, "trois");
    let third_id = env.last_message().id;
    let fourth = post(&env, &orchestrator, "quatre");
    let fourth_id = env.last_message().id;
    settle().await;

    let mut events = env.service.subscribe();
    orchestrator.withdraw(&second_id).expect("withdraw");
    assert_eq!(orchestrator.queued_message_ids(), [third_id, fourth_id]);
    let removed: Vec<Vec<String>> = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::Withdrawn(ids) => Some(ids),
            _ => None,
        })
        .collect();
    assert_eq!(removed.len(), 1);
    assert_eq!((removed[0].len(), &removed[0][0]), (2, &second_id));
    assert_eq!(texts(&env), ["un", "trois", "quatre"]);
    // The run ahead goes on: withdrawing starts nothing early.
    assert_eq!(prompts(&script), ["un"]);

    script.release(3);
    for run in [first, second, third, fourth] {
        run.await.expect("run");
    }
    assert_eq!(prompts(&script), ["un", "trois", "quatre"]);
    assert!(!orchestrator.is_busy());
    // Nor does a session that reads the thread again hear of it.
    orchestrator.rotate_sessions().expect("rotate");
    script.release(1);
    post(&env, &orchestrator, "cinq").await.expect("fifth");
    let recap = prompts(&script).remove(3);
    assert!(recap.contains("Master: quatre"), "{recap}");
    assert!(
        !recap.contains("deux") && !recap.contains("Aucun agent actif"),
        "{recap}"
    );
}

#[tokio::test]
async fn lowers_the_busy_flag_when_the_only_message_left_was_withdrawn() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let first = post(&env, &orchestrator, "un");
    let second = post(&env, &orchestrator, "deux");
    let second_id = env.last_message().id;
    settle().await;
    orchestrator.withdraw(&second_id).expect("withdraw");
    stop_current(&orchestrator);
    first.await.expect("first");
    second.await.expect("second");
    assert!(!orchestrator.is_busy());
    assert_eq!(prompts(&script), ["un"]);
}

#[tokio::test]
async fn refuses_to_withdraw_a_message_that_is_not_waiting() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let first = post(&env, &orchestrator, "un");
    let first_id = env.last_message().id;
    let second = post(&env, &orchestrator, "deux");
    let second_id = env.last_message().id;
    settle().await;
    let refused = |id: &str| {
        let Err(Error::Refusal(message)) = orchestrator.withdraw(id) else {
            panic!("withdrawal of {id} accepted");
        };
        assert_eq!(message, "ce message n'attend plus : il ne peut plus être retiré");
    };
    // Started already, then unknown.
    refused(&first_id);
    refused("unknown");
    script.release(1);
    first.await.expect("first");
    settle().await;
    refused(&second_id);
    script.release(1);
    second.await.expect("second");
    assert_eq!(prompts(&script), ["un", "deux"]);
    assert_eq!(texts(&env).len(), 4);
    assert!(script.dropped().is_empty());
}

/// A channel already named and summed up, as the main session opens one.
fn open_channel(env: &Env, title: &str) -> String {
    let channel = env.service.create_channel(title, false, None, None).expect("channel");
    env.service
        .describe_channel(&channel.id, None, Some("Le panier de la boutique."), None)
        .expect("summary");
    channel.id
}

#[tokio::test]
async fn names_a_new_channel_from_its_first_message_and_never_again() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    let channel = env.service.open_channel(&Default::default()).expect("channel");
    script.answer(said(
        r#"{"title": "TVA des factures", "summary": "Ajouter le numéro de TVA."}"#,
        "naming-1",
    ));
    orchestrator
        .name_channel(channel.id.clone(), "Il manque la TVA".to_owned())
        .await;
    let named = env.store.require_channel(&channel.id).expect("channel");
    assert_eq!(
        (named.title.as_str(), named.summary.as_deref()),
        ("TVA des factures", Some("Ajouter le numéro de TVA."))
    );
    assert_eq!(script.runs()[0].scope, RunScope::Naming);
    assert_eq!(script.runs()[0].model, "haiku");
    orchestrator.name_channel(channel.id, "Autre chose".to_owned()).await;
    assert_eq!(script.runs().len(), 1);
}

#[tokio::test]
async fn names_a_channel_from_its_words_when_the_model_fails() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    let channel = env.service.open_channel(&Default::default()).expect("channel");
    script.fail("quota");
    orchestrator
        .name_channel(channel.id.clone(), "Il manque la TVA".to_owned())
        .await;
    let named = env.store.require_channel(&channel.id).expect("channel");
    assert_eq!(named.title, "Il manque la TVA");
}

#[tokio::test]
async fn brings_the_answer_of_a_channel_back_to_the_main_thread() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    let channel_id = open_channel(&env, "Panier");
    script.answer(said("Le total est corrigé.", "there-1"));
    orchestrator.route(None, &channel_id, "Où en est-on ?").expect("route");
    settle().await;
    let told = orchestrator.conversation(&None).expect("main").pop().expect("answer");
    assert_eq!(told.text, "**Panier**\n\nLe total est corrigé.");
    assert_eq!(told.actions, [MessageAction::Channel { channel_id }]);
}

#[tokio::test]
async fn tells_a_long_answer_of_a_channel_again_and_never_cuts_it() {
    let long = format!("{} Fin.", "Le déploiement avance. ".repeat(40));
    for (worded, expected) in [
        (
            said("Le déploiement est en cours, je vous avertis.", "news-1"),
            "Le déploiement est en cours, je vous avertis.".to_owned(),
        ),
        (said("", "news-1"), format!("**Panier**\n\n{long}")),
    ] {
        let (env, script) = (Env::new(), Script::default());
        let orchestrator = orchestrator(&env, &script);
        let channel_id = open_channel(&env, "Panier");
        script.answer(said(&long, "there-1"));
        script.answer(worded);
        orchestrator.route(None, &channel_id, "Où en est-on ?").expect("route");
        settle().await;
        let told = orchestrator.conversation(&None).expect("main").pop().expect("answer");
        assert_eq!(told.text, expected);
        let asked = &script.runs()[1].prompt;
        assert!(asked.contains("Où en est-on ?") && asked.contains(&long), "{asked}");
    }
}

#[tokio::test]
async fn keeps_its_word_on_what_it_follows() {
    let (env, script) = (Env::new(), Script::default());
    script.answer(said("-", "look-1"));
    script.answer(said("Le déploiement est passé.", "look-2"));
    let orchestrator = orchestrator(&env, &script);
    let input = serde_json::json!({ "about": "le déploiement", "check": "curl", "everyMinutes": 5, "forHours": 2 });
    let input = serde_json::from_value(input).expect("input");
    let channel_id = open_channel(&env, "Panier");
    env.service.add_follow_up(input, Some(&channel_id)).expect("followed");
    for _ in 0..3 {
        env.clock.advance_minutes(6);
        let due = env.service.take_due_follow_ups().expect("due");
        orchestrator.handle_follow_ups(due).await;
    }
    // Nothing while it runs, once when it ends, and never looked at again.
    assert_eq!(script.runs().len(), 2);
    let last = |thread| {
        orchestrator
            .conversation(&thread)
            .expect("thread")
            .pop()
            .expect("message")
            .text
    };
    assert_eq!(last(Some(channel_id)), "Le déploiement est passé.");
    assert_eq!(last(None), "**Panier**\n\nLe déploiement est passé.");
}

#[tokio::test]
async fn tells_a_habit_ran_when_its_session_says_nothing_unless_it_only_watches() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    let moments = [
        (
            "Les nouvelles MRs",
            serde_json::json!({ "type": "every", "minutes": 60 }),
        ),
        ("Mes heures", serde_json::json!({ "type": "daily", "time": "17:00" })),
    ];
    for (text, moment) in moments {
        let input = serde_json::json!({ "text": text, "moments": [moment] });
        env.service
            .save_habit(None, serde_json::from_value(input).expect("input"), None, false)
            .expect("habit");
    }
    for _ in 0..24 {
        script.answer(said("-", "main-1"));
        env.clock.advance_minutes(60);
        orchestrator
            .check_habits(env.service.take_due_habits().expect("due"))
            .await;
    }
    assert_eq!(texts(&env), ["C'est fait, rien à signaler : Mes heures"]);
}

#[tokio::test]
async fn tells_of_a_habit_only_once_it_is_done_and_leads_to_the_work_it_launched() {
    let (env, script) = (Env::new(), Script::gated());
    script.answer(said(
        "## Trois MRs attendent\n\nLa plus ancienne a deux jours.",
        "main-1",
    ));
    script.answer(said("-", "main-1"));
    let orchestrator = orchestrator(&env, &script);
    let channel_id = open_channel(&env, "Panier");
    let input = serde_json::json!({ "text": "Les nouvelles MRs", "moments": [{ "type": "every", "minutes": 60 }] });
    env.service
        .save_habit(None, serde_json::from_value(input).expect("input"), None, false)
        .expect("habit");
    env.clock.advance_minutes(60);
    let due = env.service.take_due_habits().expect("due");
    let run = tokio::spawn(orchestrator.handle_habits(due.clone()));
    settle().await;
    assert_eq!(script.runs().len(), 1);
    assert!(texts(&env).is_empty() && env.notifier.sent().is_empty());
    script.release(1);
    run.await.expect("habit");
    assert_eq!(texts(&env).len(), 1);
    assert_eq!(env.notifier.sent(), ["Trois MRs attendent"]);

    // One that only launched work leaves that work tell its own end.
    let run = tokio::spawn(orchestrator.handle_habits(due));
    settle().await;
    let notes = orchestrator.run_actions(&None).expect("run");
    notes.lock().expect("notes").channels.push(channel_id);
    script.release(1);
    run.await.expect("habit");
    assert_eq!((texts(&env).len(), env.notifier.sent().len()), (1, 1));
}

#[tokio::test]
async fn leads_from_an_answer_to_the_channel_its_work_was_launched_in() {
    let (env, script) = (Env::new(), Script::gated());
    script.answer(said("Lancé dans le channel **Panier**.", "main-1"));
    let orchestrator = orchestrator(&env, &script);
    let channel_id = open_channel(&env, "Panier");
    let run = post(&env, &orchestrator, "Corrige l'arrondi");
    settle().await;
    let notes = orchestrator.run_actions(&None).expect("run");
    notes.lock().expect("notes").channels.push(channel_id.clone());
    script.release(1);
    run.await.expect("run");
    let told = orchestrator.conversation(&None).expect("main").pop().expect("answer");
    assert_eq!(told.actions, [MessageAction::Channel { channel_id }]);
}

#[tokio::test]
async fn takes_a_run_that_ends_with_nothing_to_add_for_one_that_did_not_fail() {
    let (env, script) = (Env::new(), Script::default());
    let failed = |text: &str| ClaudeResult {
        is_error: true,
        ..said(text, "run-1")
    };
    script.answer(failed("-"));
    script.answer(failed("limite atteinte"));
    let agent = env.launch_default().await;
    let orchestrator = orchestrator(&env, &script);
    let anomaly = || Anomaly::Threshold {
        agent_id: agent.id.clone(),
    };
    let before = texts(&env).len();
    orchestrator.handle_anomaly(anomaly()).await;
    assert_eq!(texts(&env).len(), before);
    orchestrator.handle_anomaly(anomaly()).await;
    assert_eq!(
        texts(&env)[before..],
        ["Je n'ai pas pu aller au bout : limite atteinte"]
    );
}

#[tokio::test]
async fn runs_the_threads_side_by_side_each_in_its_own_session() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let channel_id = open_channel(&env, "Panier");
    let main = post(&env, &orchestrator, "un");
    let there = tokio::spawn(orchestrator.chat(
        Some(channel_id.clone()),
        "Où en est-on ?".to_owned(),
        Vec::new(),
        Vec::new(),
    ));
    settle().await;
    let runs = script.runs();
    assert_eq!(runs.len(), 2, "one thread must not wait for the other");
    assert_eq!(runs[1].scope, RunScope::Thread(Some(channel_id.clone())));
    assert!(runs[1].role.contains("Panier"), "{}", runs[1].role);
    assert_ne!(runs[0].model, runs[1].model);
    script.release(2);
    main.await.expect("main");
    there.await.expect("channel");
    let page = env.service.thread(Some(&channel_id), None, None).expect("thread");
    assert_eq!(page.messages.len(), 1);
    assert_eq!(orchestrator.conversation(&None).expect("main").len(), 2);
}

#[tokio::test]
async fn a_request_handed_to_a_channel_says_who_hands_it() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    let (basket, export) = (open_channel(&env, "Panier"), open_channel(&env, "Export"));
    orchestrator.route(None, &export, "Ajoute la TVA").expect("route");
    orchestrator
        .route(Some(&basket), &export, "Reprends l'arrondi")
        .expect("route");
    settle().await;
    let thread = env.service.thread(Some(&export), None, None).expect("thread");
    let asked = thread
        .messages
        .iter()
        .filter(|message| message.role == MessageRole::User);
    let senders: Vec<_> = asked
        .map(|message| (message.text.as_str(), message.sender.clone()))
        .collect();
    let from_basket = MessageSender::Channel {
        title: "Panier".to_owned(),
    };
    assert_eq!(
        senders,
        [
            ("Ajoute la TVA", Some(MessageSender::MainThread)),
            ("Reprends l'arrondi", Some(from_basket)),
        ]
    );
    let prompts = prompts(&script);
    assert!(
        prompts
            .iter()
            .any(|prompt| prompt.ends_with("Channel Panier:\nReprends l'arrondi")),
        "{prompts:?}"
    );
}

#[tokio::test]
async fn the_discussion_of_a_merge_request_reads_and_relays_to_its_channel() {
    const MR: &str = "https://gitlab.com/team/shop/-/merge_requests/7";
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    let channel_id = open_channel(&env, "Panier");
    let input = CreateAgentInput {
        steps: Some(planned(&["review", "ship"])),
        channel_id: Some(channel_id.clone()),
        ..env.launch_input()
    };
    let agent = env.launch(input).await;
    env.forge.set(MR, Ok(crate::testing::reading()));
    env.walk_to(&agent.id, "ship").await;
    let fields = env.fields_for("ship", &[("mrUrl", MR), ("otherMrs", "none")]);
    env.service.complete_step(&agent.id, fields).await.expect("ship");
    let delivery = DeliveryRef {
        agent_id: agent.id,
        url: MR.to_owned(),
        head_sha: None,
    };
    let discussion = env.service.discuss_delivery(&delivery).expect("discussion");
    let question = "Pourquoi cet arrondi ?".to_owned();
    orchestrator
        .chat(Some(discussion.id.clone()), question, Vec::new(), Vec::new())
        .await;
    let run = script.runs().pop().expect("a run");
    assert_eq!(run.scope, RunScope::Discussion(discussion.id.clone()));
    assert!(run.role.contains(MR), "{}", run.role);

    orchestrator
        .relay(&discussion, "Arrondis au centime supérieur")
        .expect("relay");
    settle().await;
    let last = |id: &str| {
        let thread = env.service.thread(Some(id), None, None).expect("thread");
        let mut asked = thread.messages.into_iter().filter(|message| message.sender.is_some());
        asked.next_back()
    };
    let handed = last(&channel_id).expect("the request");
    assert_eq!(handed.text, "Arrondis au centime supérieur");
    assert!(matches!(handed.sender, Some(MessageSender::Discussion { .. })));
    assert!(last(&discussion.id).is_none());
}

#[tokio::test]
async fn hands_a_message_to_a_channel_and_takes_it_back_while_it_waits() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let channel_id = open_channel(&env, "Panier");
    env.service.archive_channel(&channel_id).expect("archive");
    orchestrator.route(None, &channel_id, "Premier").expect("route");
    orchestrator.route(None, &channel_id, "Second").expect("route");
    settle().await;
    assert!(
        env.store
            .require_channel(&channel_id)
            .expect("channel")
            .archived_at
            .is_none(),
        "a message opens an archived channel again"
    );
    let notice = orchestrator
        .conversation(&None)
        .expect("main")
        .pop()
        .expect("a notice in the main thread");
    assert_eq!(notice.text, "Je m'en occupe dans Panier");
    orchestrator.undo(&notice.id).expect("undo");
    script.release(1);
    settle().await;
    assert_eq!(prompts(&script), ["Premier"]);
    assert!(matches!(orchestrator.undo(&notice.id), Err(Error::Refusal(_))));
}

#[tokio::test]
async fn posts_nothing_when_atlas_already_showed_everything() {
    let (env, script) = (Env::new(), Script::default());
    script.answer(said("-", "orch-1"));
    let orchestrator = orchestrator(&env, &script);
    post(&env, &orchestrator, "Lance-le").await.expect("run");
    assert_eq!(texts(&env), ["Lance-le"]);
}

#[tokio::test]
async fn answers_under_the_task_and_leaves_the_thread_and_its_session_alone() {
    let (env, script) = (Env::new(), Script::default());
    script.answer(said("Depuis quel jour ?", "errand-1"));
    let orchestrator = orchestrator(&env, &script);
    let task = env.service.write_task("Recherche lente").expect("task");
    env.service.comment_task(&task.id, "C'est urgent.").expect("comment");
    assert!(env.service.task_views().expect("tasks")[0].is_answering);
    orchestrator
        .handle_errand(Errand::Comment {
            task_id: task.id.clone(),
        })
        .await;
    let answered = env.service.task_views().expect("tasks").remove(0);
    assert!(!answered.is_answering);
    let comments = answered.comments;
    assert_eq!(comments.last().expect("answer").text, "Depuis quel jour ?");
    assert!(texts(&env).is_empty());
    assert_eq!(script.runs()[0].scope, RunScope::Errand { is_deep: false });
    post(&env, &orchestrator, "Bonjour").await.expect("run");
    assert_eq!(script.runs()[1].resume_id, None);
}

#[tokio::test]
async fn words_the_end_of_a_work_and_lets_the_main_session_know_what_was_told() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    post(&env, &orchestrator, "Bonjour").await.expect("run");
    orchestrator.listen();
    let words = "J'ai fini l'analyse, je m'attaque à la recherche.";
    script.answer(said(words, "news-1"));
    script.fail("plus de réseau");
    let mut titles = Vec::new();
    for _ in 0..2 {
        let agent = env.launch_with(&["tache"]).await;
        env.close_step(&agent.id).await;
        settle().await;
        titles.push(agent.title);
    }
    let told: Vec<String> = env
        .service
        .thread(None, None, None)
        .expect("main thread")
        .messages
        .into_iter()
        .skip(2)
        .map(|message| message.text)
        .collect();
    assert_eq!(told[0], words);
    assert!(
        told[1].starts_with(&format!("J'ai terminé **{}**.", titles[1])),
        "{told:?}"
    );
    let news = &script.runs()[1];
    assert_eq!((&news.scope, &news.resume_id), (&RunScope::News, &None));
    assert_eq!(news.model, "haiku", "the model of the main thread is not spent on this");

    post(&env, &orchestrator, "Parfait, continue").await.expect("run");
    post(&env, &orchestrator, "Et ensuite ?").await.expect("run");
    let prompts = prompts(&script);
    let [.., first, second] = prompts.as_slice() else {
        panic!("two runs")
    };
    assert!(first.contains(words) && first.ends_with("Parfait, continue"), "{first}");
    assert!(!second.contains(words), "{second}");
}

#[tokio::test]
async fn the_main_session_is_told_once_of_all_that_atlas_posted_without_it() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let report = |text: &str| {
        env.service
            .report_to_master(text, MessageKind::Notice)
            .expect("a report");
    };
    report("Avant tout message.");
    let first = post(&env, &orchestrator, "Bonjour");
    settle().await;
    report("Pendant la réponse.");
    script.release(3);
    first.await.expect("run");
    report("Après la réponse.");
    post(&env, &orchestrator, "Pourquoi ?").await.expect("run");
    post(&env, &orchestrator, "Et ensuite ?").await.expect("run");
    let prompts = prompts(&script);
    assert!(
        prompts[0].contains("- Avant tout message.\n\nBonjour"),
        "{}",
        prompts[0]
    );
    assert!(
        prompts[1].ends_with(":\n- Pendant la réponse.\n- Après la réponse.\n\nPourquoi ?"),
        "{}",
        prompts[1]
    );
    assert_eq!(prompts[2], "Et ensuite ?");
}

#[tokio::test]
async fn the_session_of_a_channel_is_told_of_what_atlas_posted_there_and_nowhere_else() {
    let (env, script) = (Env::new(), Script::default());
    let orchestrator = orchestrator(&env, &script);
    let channel_id = open_channel(&env, "Panier");
    let say = |text: &str| {
        let message = ThreadMessage {
            channel_id: Some(channel_id.clone()),
            text: text.to_owned(),
            sender: None,
        };
        orchestrator.say(message).expect("message");
    };
    say("Bonjour");
    settle().await;
    for (text, channel) in [("Ici.", Some(channel_id.as_str())), ("Ailleurs.", None)] {
        env.service
            .report_in_thread(text, MessageKind::Notice, channel)
            .expect("a report");
    }
    say("Pourquoi ?");
    settle().await;
    say("Et ensuite ?");
    settle().await;
    let prompts = prompts(&script);
    let [_, second, third] = prompts.as_slice() else {
        panic!("three runs: {prompts:?}")
    };
    assert!(second.ends_with(":\n- Ici.\n\nPourquoi ?"), "{second}");
    assert_eq!(third, "Et ensuite ?");
}

#[tokio::test]
async fn a_restart_loses_nothing_of_what_came_since_the_master_wrote() {
    let (env, script) = (Env::new(), Script::default());
    post(&env, &orchestrator(&env, &script), "Bonjour").await.expect("run");
    for index in 0..10 {
        env.service
            .report_to_master(&format!("Nouvelle {index}."), MessageKind::Notice)
            .expect("a report");
    }
    let restarted = orchestrator(&env, &script);
    restarted.rotate_sessions().expect("rotate");
    post(&env, &restarted, "La première ?").await.expect("run");
    let prompt = prompts(&script).remove(1);
    assert!(
        prompt.contains("Master: Bonjour\n") && prompt.contains("You: Nouvelle 0."),
        "{prompt}"
    );
}

#[tokio::test]
async fn does_the_habits_due_together_in_the_conversation_of_the_main_thread() {
    let (env, script) = (Env::new(), Script::default());
    script.answer(said("Deux points ce matin.", "main-1"));
    script.answer(said("Le premier.", "main-1"));
    let orchestrator = orchestrator(&env, &script);
    for text in ["Un point sur les tickets", "Les dépendances"] {
        let input = serde_json::from_value(
            serde_json::json!({ "text": text, "moments": [{ "type": "every", "minutes": 60 }] }),
        );
        env.service
            .save_habit(None, input.expect("input"), None, false)
            .expect("habit");
    }
    env.clock.advance_minutes(60);
    orchestrator
        .handle_habits(env.service.take_due_habits().expect("due"))
        .await;
    assert_eq!(texts(&env), ["Deux points ce matin."]);
    let prompt = &prompts(&script)[0];
    assert!(
        prompt.contains("Un point sur les tickets") && prompt.contains("Les dépendances"),
        "{prompt}"
    );
    post(&env, &orchestrator, "Lequel d'abord ?").await.expect("run");
    assert_eq!(script.runs()[1].resume_id.as_deref(), Some("main-1"));
}

#[tokio::test]
async fn tells_at_the_point_of_the_day_what_was_kept_for_it_and_only_then_counts_it_as_told() {
    let (env, script) = (Env::new(), Script::default());
    script.answer(said("-", "main-1"));
    script.answer(said("Une question vous attend.", "main-1"));
    let orchestrator = orchestrator(&env, &script);
    let input = serde_json::json!({ "title": "Couleur", "canDoAlone": false, "missing": "Laquelle ?" });
    env.service
        .save_task(None, serde_json::from_value(input).expect("input"), None, true)
        .expect("task");
    env.service
        .set_onboarding_step(crate::contract::OnboardingStep::Done)
        .expect("welcomed");
    env.service.set_up_points().expect("points");
    for habit in env.service.habit_views().expect("habits") {
        env.service.change_habit(&habit.id, None, Some(true)).expect("on");
        let every_day = [1, 2, 3, 4, 5, 6, 7];
        env.service
            .set_point(&habit.id, Some("09:00"), Some(&every_day))
            .expect("same hour");
    }
    let untold = || env.service.news_for_point().expect("news").lines.len();
    for left in [1, 0] {
        // The three of them are due at once: one only is told.
        for _ in 0..24 {
            env.clock.advance_minutes(60);
            orchestrator
                .check_habits(env.service.take_due_habits().expect("due"))
                .await;
            if script.runs().len() == 2 - left {
                break;
            }
        }
        assert_eq!(untold(), left);
    }
    let prompt = &prompts(&script)[1];
    assert_eq!(prompt.matches(" point: he ").count(), 1, "{prompt}");
    assert!(prompt.contains("Couleur") && prompt.contains("Laquelle ?"), "{prompt}");
}

#[tokio::test]
async fn asks_the_master_about_a_habit_whose_reading_understood_nothing() {
    let (env, script) = (Env::new(), Script::default());
    script.answer(said("-", "errand-1"));
    let orchestrator = orchestrator(&env, &script);
    let habit = env.service.write_habit("Fais au mieux").expect("habit");
    orchestrator.handle_new_habit(habit.id).await;
    let habit = env.service.habit_views().expect("habits").remove(0);
    assert_eq!(habit.state, crate::contract::HabitState::Unclear);
    assert!(habit.problem.is_some());
    assert!(texts(&env).is_empty());
}

#[tokio::test]
async fn says_in_english_that_a_stopped_run_had_done_nothing() {
    crate::language::speak(Language::En);
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    // No message of the master to give back: the stop is told.
    let run = tokio::spawn(orchestrator.handle_habits(Vec::new()));
    settle().await;
    stop_current(&orchestrator);
    run.await.expect("run");
    assert_eq!(env.last_message().text, "Request stopped before any action.");
}

#[tokio::test]
async fn forgets_the_stopped_run_with_the_conversation_on_a_reset() {
    let (env, script) = (Env::new(), Script::gated());
    let orchestrator = orchestrator(&env, &script);
    let run = post(&env, &orchestrator, "un");
    settle().await;
    stop_current(&orchestrator);
    run.await.expect("run");
    env.clock.advance_minutes(1);
    orchestrator.reset().expect("reset");
    env.clock.advance_minutes(1);
    script.release(1);
    post(&env, &orchestrator, "deux").await.expect("second");
    assert_eq!(prompts(&script)[1], "deux");
}
