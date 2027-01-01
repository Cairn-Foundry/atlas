// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The life of an agent, driven the way the daemon drives it: real git, real registry, fake terminals.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{Value, json};

use super::sessions::{PASTE_SUBMIT_DELAY, quote_argument, session_agent_args};
use super::steps::field_text;
use super::*;
use crate::contract::{
    CatalogueChange, CatalogueDecision, CreateAgentInput, MergeRequestState, PendingPlanView, PipelineState,
    PlanDecision, PlanDecisionInput, RepoInput, StepState, StepUsage,
};
use crate::forge::ForgeReading;
use crate::prompts::{NO_BRANCH_NOTICE, PENDING_MESSAGE_PROMPT, RESUME_PROMPT, SECTION_HELD_NOTICE};
use crate::store::to_agent_view;
use crate::testing::{DAEMON_URL, Env, git, ids, init_repository, planned, reading, refusal, settle};

const DEFAULT_BRANCH: &str = "feat/PROJ-224/relancesParEMail";

/// Lets what a fake terminal just reported reach the service.
async fn tick() {
    tokio::time::sleep(Duration::from_millis(20)).await;
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).expect("file")).expect("json")
}

fn request_id(wakeup: &Wakeup) -> u64 {
    match wakeup {
        Wakeup::Approval(request) => request.id,
        other => panic!("not an approval request: {other:?}"),
    }
}

fn text(value: &str) -> FieldValue {
    FieldValue::Text(value.to_owned())
}

mod launching_an_agent {
    use super::*;

    #[tokio::test]
    async fn creates_a_worktree_on_a_named_branch_and_starts_claude_code_with_the_atlas_wiring() {
        let env = Env::new();
        let input = CreateAgentInput {
            branch_type: Some("fix".to_owned()),
            branch_name: Some("renameShopAccount".to_owned()),
            ..env.launch_input()
        };
        let agent = env.launch(input).await;
        assert_eq!(
            (agent.branch.as_str(), agent.base_branch.as_str()),
            ("fix/PROJ-224/renameShopAccount", "main")
        );
        assert!(agent.owns_worktree);
        assert_eq!(agent.step_id, "qualification");
        let worktree = Path::new(&agent.worktree_path);
        assert_eq!(worktree.parent(), Some(env.home.join("worktrees").as_path()));
        assert!(agent.worktree_path.contains("proj-224-"));
        assert_eq!(
            git(Path::new(&agent.worktree_path), &["rev-parse", "--abbrev-ref", "HEAD"]),
            agent.branch
        );

        let session = env.terminals.last();
        assert_eq!(session.request.command, "claude");
        assert_eq!(session.request.cwd, agent.worktree_path);
        assert_eq!(session.arg("--session-id"), agent.live_session_id.as_deref());
        assert_eq!(session.arg("--model"), Some("sonnet"));
        assert_eq!(session.arg("--allowedTools"), Some("mcp__atlas"));
        assert_eq!(session.arg("--disallowedTools"), None);
        assert_eq!(session.arg("--permission-mode"), Some("bypassPermissions"));
        assert_eq!(session.arg("--effort"), Some("high"));
        assert_eq!(session.request.args[session.request.args.len() - 2], "--");
        assert!(session.prompt().contains("PROJ-224") && !session.prompt().contains('"'));
        assert_eq!(
            (session.env("ATLAS_AGENT_ID"), session.env("ATLAS_TOKEN")),
            (
                Some(agent.id.as_str()),
                Some(crate::server::agent_token("secret", &agent.id).as_str())
            )
        );
        assert_eq!(session.env("ATLAS_SESSION_ID"), agent.live_session_id.as_deref());
        assert_eq!(
            (session.env("PATH"), session.env("CLAUDECODE")),
            (Some("/usr/bin"), None)
        );
    }

    #[tokio::test]
    async fn marks_the_repository_trusted_for_claude_code() {
        let env = Env::new();
        env.launch_default().await;
        let state = read_json(&env.home.parent().expect("root").join("claude.json"));
        assert_eq!(state["projects"][env.repo_path()]["hasTrustDialogAccepted"], true);
    }

    #[tokio::test]
    async fn gives_the_agent_the_default_workflow_and_tells_the_user_in_a_launch_card() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let bricks: Vec<&str> = agent.steps.iter().map(|step| step.brick_id.as_str()).collect();
        assert_eq!(bricks, env.config.default_steps);
        let message = env.last_message();
        assert_eq!(
            (message.kind, message.text.as_str()),
            (MessageKind::Launch, "Lancé avec le parcours par défaut.")
        );
        assert_eq!(message.agent_id.as_deref(), Some(agent.id.as_str()));
        let card = message.card.expect("card");
        assert_eq!(card.ticket_ref.as_deref(), Some("PROJ-224"));
        assert_eq!(
            card.steps[0],
            CardStep {
                name: "Qualification".to_owned(),
                state: StepState::Current
            }
        );
        assert_eq!(message.actions, [MessageAction::Session]);
    }

    #[tokio::test]
    async fn leaves_a_disabled_brick_out_of_the_default_workflow() {
        let env = Env::new();
        env.service.set_brick_enabled("plan", false).expect("disable");
        let agent = env.launch_default().await;
        let bricks: Vec<&str> = agent.steps.iter().map(|step| step.brick_id.as_str()).collect();
        let expected: Vec<&String> = env.config.default_steps.iter().filter(|step| *step != "plan").collect();
        assert_eq!(bricks, expected);
    }

    #[tokio::test]
    async fn starts_where_the_orchestrator_says_the_earlier_bricks_recorded_as_done_outside_atlas() {
        let env = Env::new();
        let input = CreateAgentInput {
            steps: Some(planned(&["qualification", "implementation", "tests"])),
            start_at: Some("implementation".to_owned()),
            reason: Some("Code déjà qualifié.".to_owned()),
            ..env.launch_input()
        };
        let agent = env.launch(input).await;
        assert_eq!(
            env.path(&agent.id),
            ["qualification:external", "implementation:current", "tests:upcoming"]
        );
        assert_eq!(env.last_message().text, "Code déjà qualifié.");
    }

    #[tokio::test]
    async fn refuses_a_workflow_that_breaks_a_dependency_names_an_unknown_brick_or_starts_off_the_list() {
        let env = Env::new();
        let with = |steps: &[&str], start_at: Option<&str>| CreateAgentInput {
            steps: Some(planned(steps)),
            start_at: start_at.map(str::to_owned),
            ..env.launch_input()
        };
        assert_eq!(
            refusal(env.service.launch(with(&["implementation", "ship"], None)).await),
            "parcours refusé : ship doit venir après review ou address-threads"
        );
        assert!(
            refusal(env.service.launch(with(&["ghost"], None)).await)
                .starts_with("parcours refusé : brique inconnue : ghost.")
        );
        assert_eq!(
            refusal(env.service.launch(with(&["tache"], Some("ship"))).await),
            "startAt (ship) ne figure pas dans le parcours"
        );
        assert_eq!(env.terminals.count(), 0);
        assert!(env.store.list_agents(true).expect("agents").is_empty());
    }

    #[tokio::test]
    async fn works_on_an_existing_branch_in_an_existing_worktree_or_in_the_project_folder_when_asked() {
        let env = Env::new();
        git(&env.repo, &["branch", "fix/existing"]);
        let on_branch = env
            .launch(CreateAgentInput {
                branch: Some("fix/existing".to_owned()),
                ..env.launch_input()
            })
            .await;
        assert_eq!(
            (on_branch.branch.as_str(), on_branch.owns_worktree),
            ("fix/existing", true)
        );
        env.service.archive(&on_branch.id).expect("archive");

        let in_worktree = env
            .launch(CreateAgentInput {
                worktree_path: Some(on_branch.worktree_path.clone()),
                ..env.launch_input()
            })
            .await;
        assert_eq!(in_worktree.worktree_path, on_branch.worktree_path);
        assert_eq!(
            (in_worktree.branch.as_str(), in_worktree.owns_worktree),
            ("fix/existing", false)
        );

        let in_place = env
            .launch(CreateAgentInput {
                in_place: Some(true),
                ..env.launch_input()
            })
            .await;
        assert_eq!(
            (
                in_place.worktree_path.as_str(),
                in_place.branch.as_str(),
                in_place.owns_worktree
            ),
            (env.repo_path().as_str(), "main", false)
        );
    }

    #[tokio::test]
    async fn creates_a_branch_found_nowhere_only_when_the_launch_names_its_base() {
        let env = Env::new();
        git(&env.repo, &["branch", "develop"]);
        let shared = || CreateAgentInput {
            branch: Some("feat/pack-traveler".to_owned()),
            ..env.launch_input()
        };
        assert_eq!(
            refusal(env.service.launch(shared()).await),
            "préparation du dossier de travail impossible : la branche feat/pack-traveler n'existe ni dans le dépôt ni sur origin"
        );

        let agent = env
            .launch(CreateAgentInput {
                base_branch: Some("develop".to_owned()),
                ..shared()
            })
            .await;
        assert_eq!(
            (agent.branch.as_str(), agent.base_branch.as_str(), agent.owns_worktree),
            ("feat/pack-traveler", "develop", true)
        );
    }

    #[tokio::test]
    async fn never_puts_two_active_agents_in_the_same_folder() {
        let env = Env::new();
        let in_place = || CreateAgentInput {
            in_place: Some(true),
            ..env.launch_input()
        };
        env.launch(in_place()).await;
        let message = refusal(env.service.launch(in_place()).await);
        assert_eq!(
            message,
            format!(
                "PROJ-224 travaille déjà dans {} : deux agents ne partagent pas un dossier",
                env.repo_path()
            )
        );
    }

    #[tokio::test]
    async fn words_a_git_refusal_for_the_orchestrator() {
        let env = Env::new();
        let on_main = CreateAgentInput {
            branch: Some("main".to_owned()),
            ..env.launch_input()
        };
        assert_eq!(
            refusal(env.service.launch(on_main).await),
            "préparation du dossier de travail impossible : main est ouverte dans le dossier principal du projet : l'utilisateur doit demander explicitement d'y travailler (inPlace)"
        );
    }

    #[tokio::test]
    async fn reviews_a_merge_request_from_its_link_and_asks_for_it_when_it_is_missing() {
        let env = Env::new();
        let review = |mr_url: Option<&str>| CreateAgentInput {
            steps: Some(planned(&["review-mr"])),
            mr_url: mr_url.map(str::to_owned),
            ..env.launch_input()
        };
        assert_eq!(
            refusal(env.service.launch(review(None)).await),
            "ce parcours relit une merge request : donne son lien dans mrUrl"
        );
        let agent = env.launch(review(Some("https://gitlab.example/mr/9"))).await;
        // Work that never commits gets a folder, not a branch of its own.
        assert_eq!(agent.branch, "");
        assert_eq!(
            git(Path::new(&agent.worktree_path), &["rev-parse", "--abbrev-ref", "HEAD"]),
            "HEAD"
        );
        assert!(
            env.terminals
                .last()
                .prompt()
                .starts_with("/deep-review https://gitlab.example/mr/9 post")
        );
        assert_eq!(env.terminals.last().arg("--disallowedTools"), None);
    }

    #[tokio::test]
    async fn points_the_mcp_config_at_the_agent_url_with_the_token_and_wires_every_hook() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let session = env.terminals.last();
        let mcp = read_json(Path::new(session.arg("--mcp-config").expect("mcp config")));
        assert_eq!(
            mcp["mcpServers"]["atlas"]["url"],
            format!(
                "{DAEMON_URL}/mcp/agent/{}?session={}",
                agent.id,
                agent.live_session_id.as_deref().expect("session")
            )
        );
        assert_eq!(
            mcp["mcpServers"]["atlas"]["headers"]["Authorization"],
            format!("Bearer {}", crate::server::agent_token("secret", &agent.id))
        );
        let settings = read_json(Path::new(session.arg("--settings").expect("settings")));
        let hooks = settings["hooks"].as_object().expect("hooks");
        assert_eq!(
            hooks.keys().collect::<Vec<_>>(),
            [
                "Stop",
                "Notification",
                "PostToolUse",
                "SessionStart",
                "UserPromptSubmit",
                "StopFailure",
                "PreToolUse"
            ]
        );
        assert_eq!(
            settings["statusLine"]["command"],
            "\"/opt/atlas/atlas-daemon\" hook status-line"
        );
        // A sensitive action Atlas cannot judge does not go through.
        assert_eq!(hooks["PreToolUse"][0]["hooks"][0]["onFailure"], "block");
        assert_eq!(
            hooks["SessionStart"][0]["hooks"][0]["command"],
            "\"/opt/atlas/atlas-daemon\" hook session-start"
        );
    }

    #[tokio::test]
    async fn names_a_new_branch_from_the_pattern_the_ticket_and_the_title() {
        let env = Env::new();
        let input = CreateAgentInput {
            ticket_ref: "SHOP 12 / été".to_owned(),
            title: Some("Corriger l'envoi".to_owned()),
            ..env.launch_input()
        };
        assert_eq!(env.launch(input).await.branch, "feat/SHOP-12-t-/corrigerLEnvoi");
    }

    #[tokio::test]
    async fn never_makes_up_a_ticket_for_a_work_that_has_none() {
        let env = Env::new();
        let input = CreateAgentInput {
            ticket_ref: String::new(),
            title: Some("Corriger l'envoi".to_owned()),
            ..env.launch_input()
        };
        let agent = env.launch(input.validated().expect("input")).await;
        assert_eq!((agent.ticket(), agent.full_name().as_str()), (None, "Corriger l'envoi"));
        assert_eq!(agent.branch.matches("corrigerLEnvoi").count(), 1, "{}", agent.branch);
        env.walk_to(&agent.id, "implementation").await;
        let brief = env.service.next_step(&agent.id).expect("brief");
        assert!(!brief.contains("of the ticket"), "{brief}");
        assert!(env.messages().iter().all(|message| {
            let card = message.card.as_ref();
            card.is_none_or(|card| card.ticket_ref.is_none())
        }));
    }

    #[tokio::test]
    async fn takes_a_brick_the_user_edited_without_a_restart_and_refuses_one_that_does_not_hold() {
        let env = Env::new();
        let brick = env.home.join("bricks/qualification.yml");
        let source = std::fs::read_to_string(&brick).expect("brick");
        std::fs::write(&brick, source.replace("name: Qualification", "name: Cadrage")).expect("edit");
        let agent = env.launch_default().await;
        assert_eq!(agent.steps[0].name, "Cadrage");

        std::fs::write(&brick, "id: qualification\n").expect("broken edit");
        let other = env
            .launch(CreateAgentInput {
                ticket_ref: "PROJ-225".to_owned(),
                ..env.launch_input()
            })
            .await;
        assert_eq!(other.steps[0].name, "Cadrage");
        let warnings: Vec<String> = env
            .messages()
            .into_iter()
            .map(|message| message.text)
            .filter(|text| text.starts_with("Les briques modifiées ne sont pas prises en compte"))
            .collect();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("qualification.yml"), "{}", warnings[0]);
    }

    #[tokio::test]
    async fn blocks_the_agent_with_a_way_to_resume_when_claude_code_cannot_start() {
        let env = Env::new();
        *env.terminals.failure.lock().expect("failure") =
            Some("lancement de claude impossible : introuvable".to_owned());
        let agent = env.service.launch(env.launch_input()).await.expect("launch");
        assert_eq!(
            (agent.status, agent.status_reason.as_deref(), agent.live_session_id),
            (
                AgentStatus::Blocked,
                Some("lancement de claude impossible : introuvable"),
                None
            )
        );
        assert!(!env.service.has_live_session(&agent.id));
        assert_eq!(env.last_message().actions, [MessageAction::Resume]);
        // Claude Code is back: the agent picks its first step up in the folder made for it.
        *env.terminals.failure.lock().expect("failure") = None;
        let resumed = env.service.resume(&agent.id, None).expect("resume");
        assert_eq!(resumed.status, AgentStatus::Working);
        assert!(env.service.has_live_session(&agent.id));
    }
}

mod the_prompt_cache_ttl_of_a_session {
    use super::*;
    use crate::brick::CacheTtl;

    const VARIABLE: &str = "CLAUDE_CODE_PROMPT_CACHE_TTL";
    const SUBAGENT_VARIABLE: &str = "CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL";

    /// Replaces the `cacheTtl` line of the user's copy of a shipped brick.
    fn rewrite_cache_ttl(env: &Env, brick_id: &str, line: &str) {
        let path = env.home.join("bricks").join(format!("{brick_id}.yml"));
        let source = std::fs::read_to_string(&path).expect("brick");
        assert!(source.contains("cacheTtl: 5m\n"), "{brick_id}");
        std::fs::write(path, source.replace("cacheTtl: 5m\n", line)).expect("edit");
    }

    #[tokio::test]
    async fn starts_each_step_session_with_the_ttl_of_its_brick() {
        let env = Env::new();
        let agent = env.launch_default().await;
        assert_eq!(env.terminals.last().env(VARIABLE), Some("5m"));
        assert_eq!(env.terminals.last().env(SUBAGENT_VARIABLE), Some("5m"));
        env.walk_to(&agent.id, "ship").await;
        assert_eq!(env.terminals.last().env(VARIABLE), Some("1h"));
        assert_eq!(env.terminals.last().env(SUBAGENT_VARIABLE), Some("1h"));
    }

    #[tokio::test]
    async fn gives_one_hour_to_a_brick_without_the_field_such_as_an_edited_copy() {
        let env = Env::new();
        rewrite_cache_ttl(&env, "qualification", "");
        env.launch_default().await;
        assert_eq!(env.terminals.last().env(VARIABLE), Some("1h"));
    }

    #[tokio::test]
    async fn lets_nothing_the_daemon_inherited_change_the_ttl_of_a_step_session() {
        let env = Env::inheriting(&[
            (VARIABLE, "5m"),
            ("claude_code_prompt_cache_ttl", "5m"),
            ("FORCE_PROMPT_CACHING_5M", "1"),
            ("Force_Prompt_Caching_5m", "1"),
            (SUBAGENT_VARIABLE, "5m"),
            ("claude_code_subagent_prompt_cache_ttl", "5m"),
            ("CLAUDE_CODE_MESSAGES_PROMPT_CACHE_TTL", "5m"),
            ("ENABLE_PROMPT_CACHING_1H", "1"),
        ]);
        rewrite_cache_ttl(&env, "qualification", "cacheTtl: 1h\n");
        env.launch_default().await;
        let session = env.terminals.last();
        let cache_variables: Vec<(&str, &str)> = session
            .request
            .env
            .iter()
            .filter(|(key, _)| key.to_ascii_uppercase().contains("PROMPT_CACH"))
            .map(|(key, value)| (key.as_str(), value.as_str()))
            .collect();
        assert_eq!(cache_variables, [(VARIABLE, "1h"), (SUBAGENT_VARIABLE, "1h")]);
    }

    #[tokio::test]
    async fn opens_another_session_for_a_step_of_another_ttl() {
        let env = Env::new();
        rewrite_cache_ttl(&env, "tests", "cacheTtl: 1h\n");
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "implementation").await;
        let reply = env.close_step(&agent.id).await;
        assert!(reply.contains("goes to another session"), "{reply}");
        assert_eq!(env.terminals.last().env(VARIABLE), Some("1h"));
    }

    #[tokio::test]
    async fn starts_the_next_session_of_a_brick_with_the_ttl_the_user_picked() {
        let env = Env::new();
        let mut events = env.service.subscribe();
        env.service
            .set_brick_cache_ttl("qualification", CacheTtl::OneHour)
            .expect("set");
        assert!(matches!(events.try_recv(), Ok(Event::Catalogue)));
        env.launch_default().await;
        assert_eq!(env.terminals.last().env(VARIABLE), Some("1h"));
    }

    #[tokio::test]
    async fn gives_a_resumed_session_the_ttl_its_brick_has_by_then() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service
            .stop(&agent.id, "l'utilisateur reprend la main")
            .expect("stop");
        rewrite_cache_ttl(&env, "qualification", "cacheTtl: 1h\n");
        env.service.resume(&agent.id, None).expect("resume");
        let session = env.terminals.last();
        assert_eq!(session.arg("--resume"), agent.live_session_id.as_deref());
        assert_eq!(session.env(VARIABLE), Some("1h"));
    }
}

mod the_prompts_along_the_chain {
    use super::*;

    #[tokio::test]
    async fn tells_a_session_who_it_is_its_whole_path_and_the_standing_rules() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let brief = env.service.on_session_start(&agent.id).expect("brief");
        assert!(brief.starts_with("You are the Atlas agent in charge of PROJ-224 (Relances par e-mail)."));
        assert!(brief.contains(&format!("branch {DEFAULT_BRANCH} (base main)")));
        assert!(
            brief.contains(
                "Your workflow: [Qualification] > Plan > Implementation > Tests > Review > Correction > Ship"
            )
        );
        assert!(brief.contains("How to work in Atlas:"));
    }

    #[tokio::test]
    async fn serves_a_step_with_its_instructions_the_fields_to_hand_over_and_only_the_sections_it_reads() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let first = env.service.next_step(&agent.id).expect("brief");
        assert!(first.starts_with("Step: Qualification\n"));
        assert!(first.contains("## Note of the user\ndélai de 7 jours"));
        assert!(first.contains("- need: "));
        env.walk_to(&agent.id, "tests").await;
        let tests = env.service.next_step_when_ready(&agent.id, true).await.expect("brief");
        assert!(tests.contains("## Qualification\nneed: need de qualification"));
        // The tests brick does not read the plan.
        assert!(!tests.contains("## Plan"));
    }

    #[tokio::test]
    async fn names_without_repeating_what_the_shared_session_was_already_handed() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "tests").await;
        let walked = env.agent(&agent.id);
        let build_session = walked.live_session_id.clone().expect("live session");
        let implementation = walked
            .steps
            .iter()
            .find(|step| step.brick_id == "implementation")
            .expect("step");
        assert_eq!(implementation.session_id.as_deref(), Some(build_session.as_str()));
        // Implementation read the qualification in this session, then wrote its own section here.
        let brief = env.service.next_step(&agent.id).expect("brief");
        assert!(
            brief.contains(&format!("## Qualification\n{SECTION_HELD_NOTICE}")),
            "{brief}"
        );
        assert!(
            brief.contains(&format!("## Implementation\n{SECTION_HELD_NOTICE}")),
            "{brief}"
        );
        assert!(!brief.contains("need de qualification"), "{brief}");
        let full = env.service.next_step_when_ready(&agent.id, true).await.expect("brief");
        assert!(!full.contains(SECTION_HELD_NOTICE), "{full}");
    }

    #[tokio::test]
    async fn refuses_a_step_closed_without_every_field_its_brick_asks_for() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let mut input = env.fields_for("qualification", &[("need", "  ")]);
        input.fields.remove("size");
        let message = refusal(env.service.complete_step(&agent.id, input).await);
        assert_eq!(
            message,
            "champs manquants dans fields : need, size. Une liste vide s'écrit \"none\"."
        );
        assert_eq!(env.agent(&agent.id).step_id, "qualification");
    }

    #[tokio::test]
    async fn has_a_step_that_moves_the_ticket_report_what_became_of_it() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "implementation").await;
        let brief = env.service.next_step(&agent.id).expect("brief");
        assert!(brief.contains("Ticket, before the work of the step:"), "{brief}");
        assert!(brief.contains("- ticketStatus: "), "{brief}");
        let mut input = env.fields_for("implementation", &[]);
        input.fields.remove("ticketStatus");
        let message = refusal(env.service.complete_step(&agent.id, input).await);
        assert!(
            message.starts_with("champs manquants dans fields : ticketStatus."),
            "{message}"
        );
        let input = env.fields_for("implementation", &[("ticketStatus", "To Do -> In progress")]);
        env.service.complete_step(&agent.id, input).await.expect("closed");
        let implementation = env
            .agent(&agent.id)
            .steps
            .into_iter()
            .find(|step| step.brick_id == "implementation");
        let output = implementation.and_then(|step| step.output).expect("output");
        assert_eq!(output["ticketStatus"], "To Do -> In progress");
    }
}

mod the_language_of_the_factory {
    use super::*;
    use crate::language::{self, Language};

    #[tokio::test]
    async fn speaks_the_language_the_user_picks_to_him_and_has_the_agents_do_the_same() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let mut events = env.service.subscribe();
        assert!(
            env.service
                .on_session_start(&agent.id)
                .expect("brief")
                .contains("The user reads French: write to him in French")
        );

        env.service.set_language(Language::En).expect("language");
        assert!(matches!(events.try_recv(), Ok(Event::Language)));
        assert_eq!(language::picked(&env.store).expect("picked"), Some(Language::En));
        // What only an agent reads stays as it was written; the rule that makes it speak follows.
        let brief = env.service.next_step(&agent.id).expect("brief");
        assert!(brief.starts_with("Step: Qualification\n"));
        assert!(brief.ends_with(
            "The user reads English: write to him in English (what you say in this terminal, your questions, a plan or a report he reads). Code, commits and merge requests follow the conventions of the repository."
        ));
        // What Atlas writes for the user is in his language from then on.
        env.service.ask_user(&agent.id, "Question").expect("ask");
        let warning = env
            .store
            .list_messages(None)
            .expect("messages")
            .pop()
            .expect("a message");
        assert_eq!(warning.text, "The agent working on PROJ-224 needs your help.");
        let refused = refusal(env.service.complete_step(&agent.id, CompleteStepInput::default()).await);
        assert_eq!(
            refused,
            "you asked the user a question with ask_user: wait for his answer in this terminal before closing the step"
        );

        env.service.set_language(Language::Fr).expect("language");
        assert_eq!(language::picked(&env.store).expect("picked"), Some(Language::Fr));
        let refused = refusal(env.service.complete_step(&agent.id, CompleteStepInput::default()).await);
        assert!(
            refused.starts_with("tu as posé une question à l'utilisateur"),
            "{refused}"
        );
    }

    #[tokio::test]
    async fn follows_the_system_until_the_user_picks_a_language() {
        let env = Env::new();
        assert_eq!(language::picked(&env.store).expect("picked"), None);
        env.store.set_value("language", "klingon").expect("value");
        assert_eq!(language::picked(&env.store).expect("picked"), None);
    }
}

mod moving_through_the_workflow {
    use super::*;

    #[tokio::test]
    async fn opens_a_fresh_session_when_the_model_or_the_group_changes_and_shares_it_otherwise() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let first = env.terminals.last();
        assert!(env.close_step(&agent.id).await.contains("goes to another session"));
        assert!(first.is_killed());
        assert_eq!(env.terminals.count(), 2);
        assert_eq!(env.terminals.last().arg("--model"), Some("opus"));

        env.close_step(&agent.id).await;
        assert_eq!(env.terminals.count(), 3);
        assert_eq!(
            (
                env.terminals.last().arg("--model"),
                env.terminals.last().arg("--resume")
            ),
            (Some("sonnet"), None)
        );

        let carried_on = env.close_step(&agent.id).await;
        assert!(carried_on.starts_with("Step Implementation closed. Go straight on to the next one, in this session."));
        assert!(carried_on.contains("Step: Tests") && carried_on.contains("- result: "));
        assert_eq!(env.terminals.count(), 3);
        let on_tests = env.agent(&agent.id);
        assert_eq!(
            (on_tests.step_id.as_str(), on_tests.status),
            ("tests", AgentStatus::Working)
        );
        assert_eq!(on_tests.steps[3].session_id, on_tests.steps[2].session_id);
    }

    #[tokio::test]
    async fn records_what_each_step_produced_how_long_it_took_and_what_it_cost() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let session_id = agent.live_session_id.clone().expect("session");
        let project = env.claude_dir.join("projects/-repo");
        std::fs::create_dir_all(&project).expect("transcripts");
        let line = r#"{"type":"assistant","timestamp":"2026-01-01T10:04:00.000Z","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Read"}],"usage":{"input_tokens":10,"output_tokens":20,"cache_read_input_tokens":300,"cache_creation_input_tokens":40}}}"#;
        std::fs::write(project.join(format!("{session_id}.jsonl")), line).expect("transcript");
        env.clock.advance_minutes(8);
        env.close_step(&agent.id).await;

        let qualification = env.agent(&agent.id).steps.remove(0);
        assert_eq!(qualification.state, StepState::Done);
        assert_eq!(qualification.started_at.as_deref(), Some("2026-01-01T10:00:00.000Z"));
        assert_eq!(qualification.ended_at.as_deref(), Some("2026-01-01T10:08:00.000Z"));
        assert_eq!(
            qualification.usage,
            Some(StepUsage {
                input_tokens: 10,
                output_tokens: 20,
                cache_read_tokens: 300,
                cache_write_tokens: 40
            })
        );
        assert_eq!(qualification.tool_calls, Some(1));
        assert_eq!(qualification.head_sha, Some(git(&env.repo, &["rev-parse", "HEAD"])));
        let output = qualification.output.expect("output");
        assert_eq!(output["need"], "need de qualification");
        assert_eq!(
            output.keys().collect::<Vec<_>>(),
            env.catalogue()["qualification"].writes.keys().collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn takes_a_list_or_a_number_where_a_field_asks_for_text() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let mut input = env.fields_for("qualification", &[]);
        input.fields.insert("risks".to_owned(), FieldValue::List(Vec::new()));
        input.fields.insert(
            "questions".to_owned(),
            FieldValue::List(ids(&["Quel délai ?", "Quelle langue ?"])),
        );
        input.fields.insert("size".to_owned(), FieldValue::Number(3.into()));
        env.service.complete_step(&agent.id, input).await.expect("complete");
        let output = env.agent(&agent.id).steps.remove(0).output.expect("output");
        assert_eq!(
            (
                output["risks"].as_str(),
                output["questions"].as_str(),
                output["size"].as_str()
            ),
            ("none", "- Quel délai ?\n- Quelle langue ?", "3")
        );
    }

    #[tokio::test]
    async fn refuses_to_close_a_step_that_changes_code_while_something_is_not_committed() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "implementation").await;
        let worktree = Path::new(&agent.worktree_path);
        std::fs::write(worktree.join("draft.txt"), "work").expect("draft");
        let message = refusal(
            env.service
                .complete_step(&agent.id, env.fields_for("implementation", &[]))
                .await,
        );
        assert!(message.starts_with(&format!(
            "git status n'est pas propre dans {} : commite ton travail",
            agent.worktree_path
        )));
        assert_eq!(env.agent(&agent.id).step_id, "implementation");

        git(worktree, &["add", "-A"]);
        git(
            worktree,
            &[
                "-c",
                "user.email=a@b.test",
                "-c",
                "user.name=A",
                "commit",
                "--quiet",
                "-m",
                "feat: draft",
            ],
        );
        env.close_step(&agent.id).await;
        let on_tests = env.agent(&agent.id);
        assert_eq!(on_tests.step_id, "tests");
        assert_eq!(on_tests.steps[2].head_sha, Some(git(worktree, &["rev-parse", "HEAD"])));
    }

    #[tokio::test]
    async fn hands_the_ship_to_a_small_model_with_the_ticket_reference_from_the_qualification() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "ship").await;
        assert_eq!(env.terminals.last().arg("--model"), Some("haiku"));
        assert!(
            env.service
                .next_step(&agent.id)
                .expect("brief")
                .contains("ticket: ticket de qualification")
        );
    }

    #[tokio::test]
    async fn keeps_every_merge_request_a_ship_opens_across_its_repositories() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "ship").await;
        let input = env.fields_for(
            "ship",
            &[
                ("mrUrl", "https://gitlab.com/team/shop/-/merge_requests/7"),
                (
                    "otherMrs",
                    "- api: https://github.com/cairn/api/pull/3\n- again https://gitlab.com/team/shop/-/merge_requests/7",
                ),
            ],
        );
        env.service.complete_step(&agent.id, input).await.expect("ship");
        let urls: Vec<String> = env
            .agent(&agent.id)
            .merge_requests
            .into_iter()
            .map(|merge_request| merge_request.url)
            .collect();
        assert_eq!(
            urls,
            [
                "https://gitlab.com/team/shop/-/merge_requests/7",
                "https://github.com/cairn/api/pull/3"
            ]
        );
        // The work is delivered at once, whatever the merge requests get back later.
        assert_eq!(env.path(&agent.id)[6..], ["ship:done"]);
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
    }

    #[tokio::test]
    async fn delivers_the_work_when_the_last_step_closes_with_the_merge_request() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "ship").await;
        let ship_session = env.terminals.last();
        assert_eq!(
            env.close_step(&agent.id).await,
            "Work delivered. This session is about to close; its id is kept for a resume."
        );
        assert!(ship_session.is_killed());
        let delivered = env.agent(&agent.id);
        assert_eq!((delivered.status, delivered.live_session_id), (AgentStatus::Done, None));
        let urls: Vec<&str> = delivered
            .merge_requests
            .iter()
            .map(|merge_request| merge_request.url.as_str())
            .collect();
        assert_eq!(urls, ["https://gitlab.example/mr/1"]);
        let message = env.last_message();
        assert_eq!(message.text, "La MR de PROJ-224 est ouverte et attend votre relecture.");
        assert_eq!(message.actions, [MessageAction::Session, MessageAction::Archive]);
        assert_eq!(message.card.expect("card").merge_requests, urls);
        assert_eq!(env.notifier.sent().last(), Some(&message.text));
        assert!(
            env.service
                .next_step(&agent.id)
                .expect("brief")
                .contains("no step left")
        );
        assert_eq!(
            refusal(env.service.complete_step(&agent.id, env.fields_for("ship", &[])).await),
            "le travail est déjà livré"
        );
    }

    #[tokio::test]
    async fn opens_no_session_for_an_agent_stopped_or_archived_while_its_next_one_was_due() {
        let env = Env::new();
        let stopped = env.launch_default().await;
        env.service
            .complete_step(&stopped.id, env.fields_for("qualification", &[]))
            .await
            .expect("complete");
        env.service
            .stop(&stopped.id, "l'utilisateur reprend la main")
            .expect("stop");
        let archived = env
            .launch(CreateAgentInput {
                ticket_ref: "PROJ-225".to_owned(),
                ..env.launch_input()
            })
            .await;
        env.service
            .complete_step(&archived.id, env.fields_for("qualification", &[]))
            .await
            .expect("complete");
        env.service.archive(&archived.id).expect("archive");
        settle().await;
        assert_eq!(env.terminals.count(), 2);
        assert!(!env.service.has_live_session(&stopped.id) && !env.service.has_live_session(&archived.id));
        assert_eq!(env.agent(&stopped.id).status, AgentStatus::Blocked);
    }

    #[tokio::test]
    async fn closes_a_step_once_when_the_agent_calls_twice() {
        let env = Env::new();
        let mut wakeups = env.wakeups();
        let agent = env.launch_default().await;
        let close = |env: &Env| {
            let (service, agent_id, input) = (
                env.service.clone(),
                agent.id.clone(),
                env.fields_for("qualification", &[]),
            );
            tokio::spawn(async move { service.complete_step(&agent_id, input).await })
        };
        // The first call waits for the orchestrator; the second one is refused while it does.
        let first = close(&env);
        wakeups.recv().await.expect("approval request");
        assert_eq!(
            refusal(close(&env).await.expect("join")),
            "cette étape attend déjà la décision de l'orchestrateur"
        );
        env.service
            .approve_step(&agent.id, "Parcours inchangé.", None)
            .expect("approve");
        first.await.expect("join").expect("reply");
        assert_eq!(env.path(&agent.id)[..2], ["qualification:done", "plan:current"]);
    }

    #[tokio::test]
    async fn closes_a_step_once_when_two_calls_wait_on_git_together() {
        let env = Env::new();
        let agent = env.launch_with(&["rapport", "tache", "rapport"]).await;
        let close = |env: &Env| {
            let (service, agent_id, input) = (env.service.clone(), agent.id.clone(), env.fields_for("rapport", &[]));
            tokio::spawn(async move { service.complete_step(&agent_id, input).await })
        };
        let (first, second) = (close(&env), close(&env));
        let outcomes = [first.await.expect("join"), second.await.expect("join")];
        let refusals: Vec<String> = outcomes
            .into_iter()
            .filter_map(std::result::Result::err)
            .map(|error| error.to_string())
            .collect();
        assert_eq!(
            refusals,
            ["l'étape Report est déjà close : appelle next_step pour la suivante"]
        );
        assert_eq!(
            env.path(&agent.id),
            ["rapport:done", "tache:current", "rapport:upcoming"]
        );
    }

    #[tokio::test]
    async fn blocks_the_agent_and_offers_to_resume_when_the_next_session_cannot_open() {
        let env = Env::new();
        let agent = env.launch_default().await;
        *env.terminals.failure.lock().expect("failure") = Some("lancement de claude impossible".to_owned());
        env.close_step(&agent.id).await;
        let blocked = env.agent(&agent.id);
        assert_eq!(
            (blocked.status, blocked.status_reason.as_deref()),
            (AgentStatus::Blocked, Some("lancement de claude impossible"))
        );
        let message = env.last_message();
        assert_eq!(
            message.text,
            "La session de PROJ-224 n'a pas pu s'ouvrir : lancement de claude impossible"
        );
        assert_eq!(
            env.card_of(MessageKind::SessionFailed).detail.as_deref(),
            Some("lancement de claude impossible")
        );
        assert_eq!(message.actions, [MessageAction::Resume]);
        env.service.resume(&agent.id, None).expect("resume");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
    }

    #[tokio::test]
    async fn keeps_the_agent_blocked_when_resuming_it_cannot_open_a_session_either() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.stop(&agent.id, "pause").expect("stop");
        *env.terminals.failure.lock().expect("failure") = Some("lancement de claude impossible".to_owned());
        assert_eq!(
            refusal(env.service.resume(&agent.id, None)),
            "lancement de claude impossible"
        );
        let blocked = env.agent(&agent.id);
        assert_eq!(
            (blocked.status, blocked.status_reason.as_deref()),
            (AgentStatus::Blocked, Some("lancement de claude impossible"))
        );
        assert!(blocked.waiting_since.is_some());
    }
}

mod validation_by_the_orchestrator {
    use super::*;

    /// Launches an agent and has it hand over its qualification, which waits for the orchestrator.
    async fn handed_over(
        env: &Env,
    ) -> (
        AgentRecord,
        mpsc::UnboundedReceiver<Wakeup>,
        tokio::task::JoinHandle<Result<String>>,
    ) {
        let mut wakeups = env.wakeups();
        let agent = env.launch_default().await;
        let (service, agent_id, input) = (
            env.service.clone(),
            agent.id.clone(),
            env.fields_for("qualification", &[]),
        );
        let closing = tokio::spawn(async move { service.complete_step(&agent_id, input).await });
        let request = wakeups.recv().await.expect("approval request");
        assert_eq!(
            request,
            Wakeup::Approval(ApprovalRequest {
                id: request_id(&request),
                agent_id: agent.id.clone(),
                step_id: agent.steps[0].id.clone()
            })
        );
        (agent, wakeups, closing)
    }

    #[tokio::test]
    async fn waits_for_the_decision_inside_the_tool_call_then_follows_the_workflow_it_set() {
        let env = Env::new();
        let (agent, _wakeups, closing) = handed_over(&env).await;
        // The fields are readable while the step waits: the orchestrator decides on them.
        assert_eq!(
            env.agent(&agent.id).steps[0].output.as_ref().expect("output")["size"],
            "size de qualification"
        );
        assert!(!closing.is_finished());
        let remaining = planned(&["implementation", "tests", "review", "correction", "ship"]);
        env.service
            .approve_step(&agent.id, "Plan retiré : petit correctif.", Some(&remaining))
            .expect("approve");
        let reply = closing.await.expect("join").expect("reply");
        assert!(reply.contains("The step Implementation goes to another session"));
        assert_eq!(
            env.path(&agent.id)[..3],
            ["qualification:done", "plan:skipped", "implementation:current"]
        );
        let decision = env.last_message();
        assert_eq!(
            (decision.kind, decision.text.as_str()),
            (MessageKind::Decision, "Plan retiré : petit correctif.")
        );
    }

    #[tokio::test]
    async fn gives_the_next_session_the_model_and_effort_set_by_the_validation() {
        let env = Env::new();
        let (agent, _wakeups, closing) = handed_over(&env).await;
        let mut remaining = planned(&["implementation", "tests", "review", "correction", "ship"]);
        remaining[0].model = Some("opus".to_owned());
        remaining[0].effort = Some(Effort::Xhigh);
        env.service
            .approve_step(&agent.id, "Implémentation lourde.", Some(&remaining))
            .expect("approve");
        closing.await.expect("join").expect("reply");
        settle().await;
        let session = env.terminals.last();
        assert_eq!(
            (session.arg("--model"), session.arg("--effort")),
            (Some("opus"), Some("xhigh"))
        );
    }

    #[tokio::test]
    async fn keeps_the_agent_on_its_step_when_the_orchestrator_sends_it_back() {
        let env = Env::new();
        let (agent, _wakeups, closing) = handed_over(&env).await;
        env.service
            .reject_step(&agent.id, "critères manquants")
            .expect("reject");
        let message = refusal(closing.await.expect("join"));
        assert_eq!(
            message,
            "l'orchestrateur renvoie l'étape Qualification : critères manquants. Complète-la, puis rappelle complete_step."
        );
        assert_eq!(env.agent(&agent.id).step_id, "qualification");
        assert_eq!(env.last_message().text, "Renvoyée à l'agent : critères manquants");
        assert_eq!(
            refusal(env.service.reject_step(&agent.id, "encore")),
            "aucune étape de cet agent n'attend de validation"
        );
    }

    #[tokio::test]
    async fn refuses_a_decision_that_breaks_the_workflow_and_leaves_the_step_waiting() {
        let env = Env::new();
        let (agent, _wakeups, closing) = handed_over(&env).await;
        let message = refusal(
            env.service
                .approve_step(&agent.id, "Livrer tout de suite.", Some(&planned(&["ship"]))),
        );
        assert_eq!(
            message,
            "parcours refusé : ship doit venir après review ou address-threads"
        );
        assert!(env.service.has_pending_approval(&agent.id) && !closing.is_finished());
        env.service
            .approve_step(&agent.id, "Parcours inchangé.", None)
            .expect("approve");
        closing.await.expect("join").expect("reply");
        assert_eq!(env.agent(&agent.id).step_id, "plan");
    }

    #[tokio::test]
    async fn restores_an_archived_agent_without_opening_a_session() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.archive(&agent.id).expect("archive");
        let terminals = env.terminals.count();
        let mut events = env.service.subscribe();

        env.service.restore(&agent.id).expect("restore");

        let restored = env.agent(&agent.id);
        assert!(restored.archived_at.is_none());
        assert_eq!(restored.status, AgentStatus::Blocked);
        assert!(restored.status_reason.is_some());
        assert!(matches!(events.try_recv(), Ok(Event::Agent(restored)) if restored.id == agent.id));
        assert_eq!(env.terminals.count(), terminals);
        assert!(!env.service.has_live_session(&agent.id));
        assert!(env.service.restore(&agent.id).is_err());
    }

    #[tokio::test]
    async fn sends_back_a_step_waiting_for_approval_when_the_agent_is_archived() {
        let env = Env::new();
        let (agent, _wakeups, closing) = handed_over(&env).await;
        env.service.archive(&agent.id).expect("archive");
        let refused = closing.await.expect("join").expect_err("sent back").to_string();
        assert!(refused.contains("agent archivé"), "{refused}");
        assert_ne!(env.agent(&agent.id).step_id, "plan");
    }

    #[tokio::test]
    async fn approves_the_step_as_it_stands_when_the_orchestrator_never_answers() {
        let env = Env::new();
        let (agent, _wakeups, closing) = handed_over(&env).await;
        // The configured timeout of the tests is one second.
        closing.await.expect("join").expect("reply");
        assert_eq!(env.agent(&agent.id).step_id, "plan");
        let decisions: Vec<String> = env
            .messages()
            .into_iter()
            .filter(|message| message.kind == MessageKind::Decision)
            .map(|message| message.text)
            .collect();
        assert_eq!(
            decisions,
            ["Orchestrateur sans décision : étape validée, parcours inchangé."]
        );
    }

    #[tokio::test]
    async fn leaves_a_later_request_alone_when_an_earlier_one_is_settled() {
        let env = Env::new();
        let mut wakeups = env.wakeups();
        let agent = env.launch_default().await;
        let hand_over = |env: &Env| {
            let (service, agent_id, input) = (
                env.service.clone(),
                agent.id.clone(),
                env.fields_for("qualification", &[]),
            );
            tokio::spawn(async move { service.complete_step(&agent_id, input).await })
        };
        let first = hand_over(&env);
        let earlier = request_id(&wakeups.recv().await.expect("first request"));
        env.service.reject_step(&agent.id, "incomplet").expect("reject");
        first.await.expect("join").expect_err("sent back");
        let second = hand_over(&env);
        let later = request_id(&wakeups.recv().await.expect("second request"));
        // The run that rejected the first request ends after the agent handed its step over again.
        env.service.settle_approval(&agent.id, earlier).expect("settle");
        assert!(env.service.has_pending_approval(&agent.id));
        env.service.settle_approval(&agent.id, later).expect("settle");
        second.await.expect("join").expect("reply");
        assert_eq!(env.path(&agent.id)[..2], ["qualification:done", "plan:current"]);
    }

    #[tokio::test]
    async fn forgets_a_request_whose_agent_hung_up_before_the_decision() {
        let env = Env::new();
        let (agent, _wakeups, closing) = handed_over(&env).await;
        closing.abort();
        closing.await.expect_err("cancelled");
        assert!(!env.service.has_pending_approval(&agent.id));
        assert_eq!(
            refusal(env.service.approve_step(&agent.id, "Parcours inchangé.", None)),
            "aucune étape de cet agent n'attend de validation"
        );
        assert_eq!(env.agent(&agent.id).step_id, "qualification");
    }

    #[tokio::test]
    async fn approves_at_once_when_nobody_supervises() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.close_step(&agent.id).await;
        assert_eq!(env.agent(&agent.id).step_id, "plan");
    }
}

mod review_passes {
    use super::*;

    async fn at_review(env: &Env) -> AgentRecord {
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "review").await;
        agent
    }

    #[tokio::test]
    async fn drops_the_planned_correction_when_the_first_pass_finds_nothing() {
        let env = Env::new();
        let agent = at_review(&env).await;
        env.close_review_step(&agent.id, 0).await;
        assert_eq!(
            env.path(&agent.id)[4..],
            ["review:done", "correction:skipped", "ship:current"]
        );
    }

    #[tokio::test]
    async fn drops_the_planned_recheck_with_the_correction_when_the_first_pass_finds_nothing() {
        let env = Env::new();
        let agent = env
            .launch_with(&[
                "qualification",
                "implementation",
                "review",
                "correction",
                "review",
                "ship",
            ])
            .await;
        env.walk_to(&agent.id, "review").await;
        env.close_review_step(&agent.id, 0).await;
        assert_eq!(
            env.path(&agent.id)[2..],
            ["review:done", "correction:skipped", "review#2:skipped", "ship:current"]
        );
    }

    #[tokio::test]
    async fn numbers_a_pass_planned_during_a_running_one_after_it() {
        let env = Env::new();
        let agent = at_review(&env).await;
        env.service
            .set_workflow(
                &agent.id,
                &planned(&["correction", "review", "ship"]),
                "revoir après correction",
            )
            .expect("workflow");
        assert_eq!(
            env.path(&agent.id)[4..],
            [
                "review:current",
                "correction:upcoming",
                "review#2:upcoming",
                "ship:upcoming"
            ]
        );
    }

    #[tokio::test]
    async fn runs_the_planned_recheck_once_as_the_next_pass_when_the_first_pass_finds_issues() {
        let env = Env::new();
        let agent = env
            .launch_with(&[
                "qualification",
                "implementation",
                "review",
                "correction",
                "review",
                "ship",
            ])
            .await;
        env.walk_to(&agent.id, "review").await;
        env.close_review_step(&agent.id, 2).await;
        assert_eq!(
            env.path(&agent.id)[2..],
            [
                "review:done",
                "correction:current",
                "review#2:upcoming",
                "review#2:skipped",
                "ship:upcoming"
            ]
        );
    }

    #[tokio::test]
    async fn demands_the_number_of_findings() {
        let env = Env::new();
        let agent = at_review(&env).await;
        let message = refusal(
            env.service
                .complete_step(&agent.id, env.fields_for("review", &[]))
                .await,
        );
        assert_eq!(
            message,
            "indique findingsAboveThreshold : le nombre de findings au seuil trouvés pendant cette passe"
        );
    }

    #[tokio::test]
    async fn alternates_corrections_and_passes_on_the_fix_commits_each_in_a_fresh_session() {
        let env = Env::new();
        let agent = at_review(&env).await;
        let first_pass = env.terminals.last();
        assert_eq!(first_pass.arg("--model"), Some("opus"));
        assert!(first_pass.prompt().starts_with(&format!(
            "/deep-review the branch {DEFAULT_BRANCH} (every commit since its base, not only the last one) of the repository {}",
            agent.worktree_path
        )));
        assert_eq!(first_pass.arg("--disallowedTools"), None);
        // deep-review and the minos subagents it launches come with the session, from ~/.atlas.
        let plugin = std::path::PathBuf::from(first_pass.arg("--plugin-dir").expect("plugin"));
        assert!(plugin.join("skills/deep-review/SKILL.md").is_file());
        assert!(plugin.join("agents/minos.md").is_file());

        env.close_review_step(&agent.id, 2).await;
        assert_eq!(
            env.path(&agent.id)[4..],
            [
                "review:done",
                "correction:current",
                "review#2:upcoming",
                "ship:upcoming"
            ]
        );
        assert_eq!(env.agent(&agent.id).steps[4].findings, Some(2));
        // The correction starts from the agent's file, not from the long build session.
        assert_eq!(env.terminals.last().arg("--resume"), None);

        env.close_step(&agent.id).await;
        let second_pass = env.terminals.last();
        let head = git(&env.repo, &["rev-parse", "HEAD"]);
        assert_eq!(
            (second_pass.arg("--model"), second_pass.arg("--resume")),
            (Some("sonnet"), None)
        );
        assert!(
            second_pass.prompt().contains(&format!("the commits {head}..HEAD"))
                && second_pass.prompt().contains("Pass 2:")
        );
        assert!(
            env.service
                .next_step(&agent.id)
                .expect("brief")
                .contains("Review pass 2, threshold")
        );

        env.close_review_step(&agent.id, 0).await;
        assert_eq!(
            env.path(&agent.id)[4..],
            ["review:done", "correction:done", "review#2:done", "ship:current"]
        );
    }

    #[tokio::test]
    async fn fixes_the_findings_before_a_ship_even_when_no_correction_was_planned() {
        let env = Env::new();
        let agent = env
            .launch_with(&["qualification", "implementation", "review", "ship"])
            .await;
        env.walk_to(&agent.id, "review").await;
        env.close_review_step(&agent.id, 1).await;
        assert_eq!(
            env.path(&agent.id)[2..],
            [
                "review:done",
                "correction:current",
                "review#2:upcoming",
                "ship:upcoming"
            ]
        );
    }

    #[tokio::test]
    async fn only_reports_when_the_review_is_the_whole_job() {
        let env = Env::new();
        let agent = env.launch_with(&["review"]).await;
        assert!(
            env.terminals
                .last()
                .prompt()
                .starts_with("/deep-review the commit HEAD of the repository")
        );
        env.close_review_step(&agent.id, 3).await;
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        assert_eq!(
            env.last_message().text,
            "PROJ-224 est terminé et attend votre relecture."
        );
        assert_eq!(
            env.last_message().actions,
            [MessageAction::Session, MessageAction::Archive]
        );
    }

    /// What the main thread was told, without the channels.
    fn told_in_main(env: &Env) -> Vec<String> {
        let page = env.service.thread(None, None, None).expect("main thread");
        page.messages.into_iter().map(|message| message.text).collect()
    }

    #[tokio::test]
    async fn hands_over_the_report_of_a_work_without_a_merge_request_and_tells_the_main_thread() {
        let env = Env::new();
        let agent = env.launch_with(&["tache", "rapport"]).await;
        env.close_step(&agent.id).await;
        let report = "# Analyse\n\nTrois requêtes sont\nlentes.\n\n## Détail\n\n- la recherche";
        env.service
            .complete_step(&agent.id, env.fields_for("rapport", &[("report", report)]))
            .await
            .expect("report");
        settle().await;
        let card = env.store.open_cards().expect("cards").remove(0);
        assert_eq!(card.content.board.expect("board").text.as_deref(), Some(report));
        let expected = format!(
            "Mon rapport sur **{}** est prêt : j'attends vos retours pour la suite.",
            agent.title
        );
        assert_eq!(told_in_main(&env), [expected]);
        // Nobody is at work there any more, but what comes next is the user's.
        let channel = env.service.channel_views(false).expect("channels").remove(0);
        assert_eq!(
            (channel.state, channel.agent_count),
            (crate::contract::ChannelState::Report, 0)
        );
    }

    #[tokio::test]
    async fn tells_the_main_thread_once_that_a_delivered_work_is_merged() {
        const MR: &str = "https://github.com/team/shop/pull/7";
        let env = Env::new();
        env.forge.set(MR, Ok(reading()));
        let agent = env
            .launch_with(&["qualification", "implementation", "review", "ship"])
            .await;
        env.walk_to(&agent.id, "ship").await;
        env.service
            .complete_step(&agent.id, env.fields_for("ship", &[("mrUrl", MR)]))
            .await
            .expect("ship");
        settle().await;
        for state in [
            MergeRequestState::Open,
            MergeRequestState::Open,
            MergeRequestState::Merged,
        ] {
            env.forge.set(MR, Ok(ForgeReading { state, ..reading() }));
            env.clock.advance_minutes(6);
            env.service.poll_merge_requests().await.expect("poll");
            settle().await;
        }
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
        let title = &agent.title;
        assert_eq!(
            told_in_main(&env),
            [
                format!("J'ai terminé **{title}** : la MR vous attend dans Livraison."),
                format!("**{title}** vient d'être mergé."),
            ]
        );
        let there: Vec<_> = env.messages().into_iter().map(|message| message.text).collect();
        assert_eq!(there.iter().filter(|text| *text == "La MR est mergée.").count(), 1);
    }

    #[tokio::test]
    async fn goes_on_reviewing_and_correcting_as_long_as_something_is_found() {
        let env = Env::new();
        let agent = at_review(&env).await;
        for _ in 0..5 {
            env.close_review_step(&agent.id, 1).await;
            assert_eq!(env.agent(&agent.id).step_id, "correction");
            env.close_step(&agent.id).await;
        }
        env.close_review_step(&agent.id, 0).await;
        let shipped = env.agent(&agent.id);
        assert_eq!(
            (shipped.status, shipped.step_id.as_str()),
            (AgentStatus::Working, "ship")
        );
        assert!(env.path(&agent.id).contains(&"review#6:done".to_owned()));
    }

    #[tokio::test]
    async fn stops_for_the_user_once_a_review_he_limited_runs_out_of_passes() {
        let env = Env::new();
        let brick = env.home.join("bricks/review.yml");
        let source = std::fs::read_to_string(&brick).expect("brick");
        std::fs::write(&brick, format!("{source}\nmaxPasses: 3\n")).expect("edit");
        let agent = at_review(&env).await;
        for _ in 0..2 {
            env.close_review_step(&agent.id, 1).await;
            env.close_step(&agent.id).await;
        }
        let sessions_before = env.terminals.count();
        let reply = env.close_review_step(&agent.id, 2).await;
        assert!(reply.starts_with("Step closed. The user is told"));
        let held = env.agent(&agent.id);
        let reason = "3 passes de review sans converger : il reste 2 findings au seuil";
        assert_eq!(
            (held.status, held.status_reason.as_deref(), held.step_id.as_str()),
            (AgentStatus::Blocked, Some(reason), "ship")
        );
        assert_eq!((held.live_session_id, env.terminals.count()), (None, sessions_before));
        assert_eq!(
            env.last_message().text,
            format!("PROJ-224 : {reason}. Que voulez-vous faire ?")
        );
        assert_eq!(env.card_of(MessageKind::Hold).detail, Some(reason.to_string()));

        env.service.resume(&agent.id, None).expect("resume");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
        assert_eq!(env.terminals.last().arg("--model"), Some("haiku"));
    }
}

mod stopping_an_agent_and_moving_it_on {
    use super::*;

    #[tokio::test]
    async fn stops_an_agent_without_taking_it_off_the_board_and_resumes_it() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let session = env.terminals.last();
        env.service
            .stop(&agent.id, "l'utilisateur reprend la main")
            .expect("stop");
        let stopped = env.agent(&agent.id);
        assert_eq!(
            (stopped.status, stopped.status_reason.as_deref()),
            (AgentStatus::Blocked, Some("arrêté : l'utilisateur reprend la main"))
        );
        assert_eq!((stopped.live_session_id, stopped.archived_at), (None, None));
        assert!(session.is_killed());

        env.clock.advance_minutes(5);
        env.service.resume(&agent.id, None).expect("resume");
        let resumed = env.agent(&agent.id);
        assert_eq!(
            (resumed.status, resumed.status_reason, resumed.step_wait_ms),
            (AgentStatus::Working, None, 5 * 60_000)
        );
        assert_eq!(env.terminals.last().arg("--resume"), agent.live_session_id.as_deref());
        assert_eq!(env.terminals.last().prompt(), RESUME_PROMPT);
        assert_eq!(
            refusal(env.service.resume(&agent.id, None)),
            "l'agent PROJ-224 a déjà une session ouverte"
        );
    }

    #[tokio::test]
    async fn gives_up_the_current_review_and_ships_in_a_fresh_session() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "review").await;
        env.close_review_step(&agent.id, 1).await;
        env.close_step(&agent.id).await;
        assert_eq!(env.path(&agent.id)[6..], ["review#2:current", "ship:upcoming"]);

        assert!(refusal(env.service.jump_to(&agent.id, &planned(&["inconnue"]), "x")).starts_with("parcours refusé"));
        assert_eq!(env.agent(&agent.id).step_id, "review");
        let review_session = env.terminals.last();
        env.service
            .jump_to(
                &agent.id,
                &planned(&["ship"]),
                "L'utilisateur livre sans attendre la review 2.",
            )
            .expect("jump");
        assert!(review_session.is_killed());
        assert_eq!(
            env.path(&agent.id)[5..],
            ["correction:done", "review#2:skipped", "ship:current"]
        );
        let jumped = env.agent(&agent.id);
        assert_eq!((jumped.status, jumped.step_id.as_str()), (AgentStatus::Working, "ship"));
        assert_eq!(env.terminals.last().arg("--model"), Some("haiku"));
        let message = env.last_message();
        assert_eq!(
            (message.kind, message.text.as_str()),
            (MessageKind::Workflow, "L'utilisateur livre sans attendre la review 2.")
        );
    }
}

mod planned_model_and_effort {
    use super::*;
    use crate::contract::PlannedStep;
    use crate::workflow::pass_model;

    fn step(brick: &str, model: Option<&str>, effort: Option<Effort>) -> PlannedStep {
        PlannedStep {
            brick: brick.to_owned(),
            model: model.map(str::to_owned),
            effort,
        }
    }

    /// What the orchestrator reads back from one of its tools.
    async fn answer_of(env: &Env, tool: &str, input: Value) -> Value {
        let orchestrator = env.tools(None);
        let call = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": tool, "arguments": input },
        });
        orchestrator.handle(call).await.expect("answer")["result"].clone()
    }

    async fn call_tool(env: &Env, tool: &str, input: Value) {
        let answer = answer_of(env, tool, input).await;
        assert!(answer["isError"].is_null(), "{tool}: {answer}");
    }

    fn models_and_efforts(agent: &AgentRecord) -> Vec<(&str, &str, Option<Effort>)> {
        agent
            .steps
            .iter()
            .filter(|step| step.state != StepState::Skipped)
            .map(|step| (step.brick_id.as_str(), step.model.as_str(), step.effort))
            .collect()
    }

    #[tokio::test]
    async fn records_them_on_the_step_and_starts_its_session_with_them() {
        for (steps, start_at) in [
            (vec![step("tache", Some("opus"), Some(Effort::High))], None),
            (
                vec![
                    step("qualification", None, None),
                    step("tache", Some("opus"), Some(Effort::High)),
                ],
                Some("tache"),
            ),
        ] {
            let env = Env::new();
            let input = CreateAgentInput {
                steps: Some(steps),
                start_at: start_at.map(str::to_owned),
                ..env.launch_input()
            };
            let agent = env.launch(input).await;
            assert_eq!(
                models_and_efforts(&agent).last(),
                Some(&("tache", "opus", Some(Effort::High)))
            );
            let session = env.terminals.last();
            assert_eq!(
                (session.arg("--model"), session.arg("--effort")),
                (Some("opus"), Some("high"))
            );
        }
    }

    #[tokio::test]
    async fn bounds_a_later_review_pass_to_the_fixes_unless_the_history_was_rewritten() {
        for is_rewritten in [false, true] {
            let env = Env::new();
            let agent = env.launch_default().await;
            env.walk_to(&agent.id, "review").await;
            let worktree = Path::new(&agent.worktree_path);
            let reviewed = git(worktree, &["rev-parse", "HEAD"]);
            env.close_review_step(&agent.id, 2).await;
            let mut commit = vec!["-c", "user.email=a@b.test", "-c", "user.name=A"];
            commit.extend(["commit", "--quiet", "--allow-empty", "-m", "fix: finding"]);
            if is_rewritten {
                commit.push("--amend");
            }
            git(worktree, &commit);
            env.close_step(&agent.id).await;

            assert_eq!(env.agent(&agent.id).step_id, "review");
            let session = env.terminals.last();
            let prompt = session.prompt();
            if is_rewritten {
                let whole = format!("the branch {}", agent.branch);
                assert!(prompt.contains(&whole) && !prompt.contains(&reviewed), "{prompt}");
            } else {
                let fixes = format!("the commits {reviewed}..HEAD");
                assert!(prompt.contains(&fixes), "{prompt}");
            }
        }
    }

    #[tokio::test]
    async fn opens_no_later_review_pass_for_an_agent_stopped_while_git_was_asked() {
        for is_stopped in [false, true] {
            let env = Env::new();
            let agent = env.launch_default().await;
            env.walk_to(&agent.id, "review").await;
            env.close_review_step(&agent.id, 2).await;
            env.close_step(&agent.id).await;
            let sessions_before = env.terminals.count();

            env.service.restart(&agent.id).expect("restart");
            if is_stopped {
                env.service.stop(&agent.id, "pause").expect("stop");
            }
            settle().await;
            let is_opened = env.agent(&agent.id).live_session_id.is_some();
            assert_eq!(
                (is_opened, env.terminals.count() - sessions_before),
                (!is_stopped, usize::from(!is_stopped))
            );
        }
    }

    #[tokio::test]
    async fn keeps_the_values_of_the_brick_for_whatever_a_step_leaves_out() {
        let env = Env::new();
        let catalogue = env.catalogue();
        let review = &catalogue["review"];
        let steps: Vec<PlannedStep> = serde_json::from_value(json!([
            "qualification",
            { "brick": "tache" },
            "review",
            "review",
        ]))
        .expect("steps");
        let input = CreateAgentInput {
            steps: Some(steps),
            ..env.launch_input()
        };
        let agent = env.launch(input).await;
        let of_brick = |id: &'static str| (id, catalogue[id].model.as_str(), catalogue[id].effort);
        assert_eq!(
            models_and_efforts(&agent),
            [
                of_brick("qualification"),
                of_brick("tache"),
                ("review", pass_model(review, 1), review.effort),
                ("review", pass_model(review, 2), review.effort),
            ]
        );
    }

    #[tokio::test]
    async fn gives_each_entry_of_a_brick_its_own_and_never_renumbers_an_asked_model_away() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "review").await;
        let steps = [
            step("correction", None, None),
            step("review", Some("fable"), Some(Effort::Max)),
            step("tache", Some("opus"), None),
            step("tache", None, Some(Effort::Low)),
        ];
        env.service
            .set_workflow(&agent.id, &steps, "Relire avec un autre modèle.")
            .expect("workflow");
        let agent = env.agent(&agent.id);
        let tache = &env.catalogue()["tache"];
        assert_eq!(
            models_and_efforts(&agent)[6..],
            [
                ("review", "fable", Some(Effort::Max)),
                ("tache", "opus", tache.effort),
                ("tache", tache.model.as_str(), Some(Effort::Low)),
            ]
        );
        let second_pass = agent
            .steps
            .iter()
            .rfind(|step| step.brick_id == "review")
            .expect("review");
        assert_eq!(second_pass.pass, 2);
    }

    #[tokio::test]
    async fn keeps_those_of_a_planned_recheck_when_the_findings_call_for_the_next_pass() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "review").await;
        let steps = [
            step("correction", None, None),
            step("review", Some("fable"), Some(Effort::Max)),
        ];
        env.service
            .set_workflow(&agent.id, &steps, "Relire avec un autre modèle.")
            .expect("workflow");
        env.close_review_step(&agent.id, 2).await;
        let agent = env.agent(&agent.id);
        let second_pass = agent
            .steps
            .iter()
            .find(|step| step.state == StepState::Upcoming && step.brick_id == "review")
            .expect("review");
        assert_eq!(
            (second_pass.pass, second_pass.model.as_str(), second_pass.effort),
            (2, "fable", Some(Effort::Max))
        );
    }

    #[tokio::test]
    async fn shares_a_session_by_the_model_and_effort_asked_for_the_step() {
        for (second, is_shared) in [
            (step("tache", Some("opus"), Some(Effort::Low)), true),
            (step("tache", Some("opus"), Some(Effort::High)), false),
            (step("tache", Some("sonnet"), Some(Effort::Low)), false),
        ] {
            let env = Env::new();
            let input = CreateAgentInput {
                steps: Some(vec![step("tache", Some("opus"), Some(Effort::Low)), second]),
                ..env.launch_input()
            };
            let agent = env.launch(input).await;
            let reply = env.close_step(&agent.id).await;
            assert_eq!(reply.contains("in this session"), is_shared, "{reply}");
        }
    }

    #[tokio::test]
    async fn resumes_the_session_of_the_group_that_has_the_model_and_effort_of_the_step() {
        let env = Env::new();
        let asked = || step("tache", Some("opus"), Some(Effort::Low));
        let input = CreateAgentInput {
            steps: Some(vec![asked(), step("tache", Some("sonnet"), None), asked()]),
            ..env.launch_input()
        };
        let agent = env.launch(input).await;
        env.close_step(&agent.id).await;
        env.close_step(&agent.id).await;
        let first = env.agent(&agent.id).steps[0].session_id.clone();
        let last = env.terminals.last();
        assert_eq!(last.arg("--resume"), first.as_deref());
        assert_eq!((last.arg("--model"), last.arg("--effort")), (Some("opus"), Some("low")));
    }

    #[tokio::test]
    async fn applies_them_when_the_agent_jumps_to_a_step() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service
            .jump_to(
                &agent.id,
                &[step("tache", Some("opus"), Some(Effort::Max))],
                "Reprendre en tâche libre.",
            )
            .expect("jump");
        let session = env.terminals.last();
        assert_eq!(
            (session.arg("--model"), session.arg("--effort")),
            (Some("opus"), Some("max"))
        );
    }

    #[tokio::test]
    async fn takes_ids_and_objects_mixed_through_every_tool_that_plans_steps() {
        let env = Env::new();
        let mut wakeups = env.wakeups();
        let mixed = |first: &str| json!([first, { "brick": "tache", "model": "opus", "effort": "max" }]);
        let launch = json!({
            "ticketRef": "PROJ-224", "title": "Relances", "repoPath": env.repo_path(),
            "steps": mixed("qualification"), "reason": "x",
        });
        call_tool(&env, "launch_agent", launch).await;
        let agent = env.store.list_agents(false).expect("agents").remove(0);
        let asserts_the_override = |tool: &str| {
            let agent = env.agent(&agent.id);
            let step = agent.steps.iter().rfind(|step| step.state != StepState::Skipped);
            let step = step.expect("step");
            assert_eq!(
                (step.brick_id.as_str(), step.model.as_str(), step.effort),
                ("tache", "opus", Some(Effort::Max)),
                "{tool}"
            );
        };
        asserts_the_override("launch_agent");

        let (service, agent_id, input) = (
            env.service.clone(),
            agent.id.clone(),
            env.fields_for("qualification", &[]),
        );
        let closing = tokio::spawn(async move { service.complete_step(&agent_id, input).await });
        wakeups.recv().await.expect("approval request");
        let approval = json!({ "agentId": agent.id, "steps": mixed("implementation"), "reason": "x" });
        call_tool(&env, "approve_step", approval).await;
        closing.await.expect("join").expect("reply");
        asserts_the_override("approve_step");

        for tool in ["set_workflow", "jump_to_step"] {
            let input = json!({ "agentId": agent.id, "steps": mixed("implementation"), "reason": "x" });
            call_tool(&env, tool, input).await;
            asserts_the_override(tool);
        }
    }

    #[tokio::test]
    async fn refuses_an_invalid_step_before_closing_the_session_or_writing_anything() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let before = env.agent(&agent.id).steps;
        let session = env.terminals.last();
        let invalid = [step("tache", Some("opus"), None), step("Not a brick", None, None)];
        let jumped = env.service.jump_to(&agent.id, &invalid, "x");
        assert!(refusal(jumped).starts_with("parcours refusé"));
        let changed = env.service.set_workflow(&agent.id, &invalid, "x");
        assert!(refusal(changed).starts_with("parcours refusé"));
        assert!(!session.is_killed());
        assert_eq!(env.agent(&agent.id).steps, before);

        for tool in ["set_workflow", "jump_to_step"] {
            for refused in [
                json!({ "brick": "tache", "effort": "ultra" }),
                json!({ "brick": "tache", "model": "" }),
                json!({ "brick": "tache", "model": "opus & calc" }),
            ] {
                let input = json!({ "agentId": agent.id, "steps": [refused], "reason": "x" });
                let answer = answer_of(&env, tool, input).await;
                assert_eq!(answer["isError"], true, "{answer}");
            }
        }
        assert!(!session.is_killed());
        assert_eq!(env.agent(&agent.id).steps, before);
    }
}

mod reasoning_effort {
    use super::*;

    fn declare_effort(env: &Env, brick_id: &str, effort: &str) {
        let path = env.home.join(format!("bricks/{brick_id}.yml"));
        let source = std::fs::read_to_string(&path).expect("brick");
        std::fs::write(&path, format!("{source}\neffort: {effort}\n")).expect("edit");
    }

    /// Every value the session was told for `--effort`, in either form.
    fn efforts(session: &crate::testing::FakeSession) -> Vec<String> {
        let args = &session.request.args;
        args.iter()
            .enumerate()
            .filter_map(|(index, argument)| match argument.strip_prefix("--effort") {
                Some("") => args.get(index + 1).cloned(),
                rest => rest.and_then(|rest| rest.strip_prefix('=')).map(str::to_owned),
            })
            .collect()
    }

    #[tokio::test]
    async fn starts_and_resumes_a_session_with_the_effort_of_its_brick_alone() {
        let env = Env::new();
        declare_effort(&env, "qualification", "max");
        let agent = env.launch_default().await;
        assert_eq!(agent.steps[0].effort, Some(Effort::Max));
        assert_eq!(efforts(&env.terminals.last()), ["max"]);

        env.service.stop(&agent.id, "pause").expect("stop");
        env.service.resume(&agent.id, None).expect("resume");
        let resumed = env.terminals.last();
        assert_eq!(resumed.arg("--resume"), agent.live_session_id.as_deref());
        assert_eq!(efforts(&resumed), ["max"]);
    }

    #[test]
    fn replaces_both_forms_of_the_effort_of_the_agent_args() {
        let agent_args = ids(&["--effort=low", "--verbose", "--effort", "high", "--effort-budget=2"]);
        assert_eq!(
            session_agent_args(&agent_args, Some(Effort::Max)),
            ids(&["--verbose", "--effort-budget=2", "--effort", "max"])
        );
        assert_eq!(session_agent_args(&agent_args, None), agent_args);
    }

    #[tokio::test]
    async fn leaves_the_agent_args_as_they_are_for_a_brick_without_effort() {
        let env = Env::new();
        let agent = env.launch_default().await;
        assert!(agent.steps.iter().all(|step| step.effort.is_none()));
        assert_eq!(efforts(&env.terminals.last()), ["high"]);
    }

    #[tokio::test]
    async fn shares_no_session_between_bricks_of_different_efforts() {
        let env = Env::new();
        declare_effort(&env, "tests", "low");
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "implementation").await;
        let sessions = env.terminals.count();
        let reply = env.close_step(&agent.id).await;
        assert!(reply.contains("goes to another session"), "{reply}");
        assert_eq!(env.terminals.count(), sessions + 1);
        let on_tests = env.terminals.last();
        assert_eq!(on_tests.arg("--resume"), None);
        assert_eq!(efforts(&on_tests), ["low"]);
    }

    #[tokio::test]
    async fn resumes_a_past_session_of_the_group_only_with_the_same_effort() {
        for (tests_effort, is_resumed) in [("low", true), ("max", false)] {
            let env = Env::new();
            declare_effort(&env, "implementation", "low");
            declare_effort(&env, "tests", tests_effort);
            let agent = env
                .launch_with(&["qualification", "implementation", "review", "tests", "ship"])
                .await;
            env.walk_to(&agent.id, "review").await;
            env.close_review_step(&agent.id, 0).await;
            let implementation = env.agent(&agent.id).steps[1].session_id.clone();
            let on_tests = env.terminals.last();
            let expected = implementation.as_deref().filter(|_| is_resumed);
            assert_eq!(on_tests.arg("--resume"), expected, "{tests_effort}");
            assert_eq!(efforts(&on_tests), [tests_effort]);
        }
    }

    #[tokio::test]
    async fn shares_a_session_by_the_effort_of_the_step_not_of_the_brick_edited_since() {
        for (at_launch, edited, is_shared) in [(Some("low"), None, false), (None, Some("low"), true)] {
            let env = Env::new();
            let path = env.home.join("bricks/tests.yml");
            let shipped = std::fs::read_to_string(&path).expect("brick");
            if let Some(effort) = at_launch {
                declare_effort(&env, "tests", effort);
            }
            let agent = env.launch_default().await;
            env.walk_to(&agent.id, "implementation").await;
            std::fs::write(&path, &shipped).expect("edit");
            if let Some(effort) = edited {
                declare_effort(&env, "tests", effort);
            }
            let reply = env.close_step(&agent.id).await;
            assert_eq!(reply.contains("in this session"), is_shared, "{at_launch:?}: {reply}");
        }
    }

    #[tokio::test]
    async fn gives_the_next_review_pass_the_effort_of_the_brick() {
        let env = Env::new();
        declare_effort(&env, "review", "xhigh");
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "review").await;
        env.close_review_step(&agent.id, 1).await;
        let passes: Vec<(u32, Option<Effort>)> = env
            .agent(&agent.id)
            .steps
            .iter()
            .filter(|step| step.brick_id == "review")
            .map(|step| (step.pass, step.effort))
            .collect();
        assert_eq!(passes, [(1, Some(Effort::Xhigh)), (2, Some(Effort::Xhigh))]);
    }

    #[tokio::test]
    async fn keeps_the_effort_of_a_step_dropped_from_the_workflow() {
        let env = Env::new();
        declare_effort(&env, "plan", "high");
        let agent = env.launch_default().await;
        env.service
            .set_workflow(
                &agent.id,
                &planned(&["implementation", "tests", "review", "ship"]),
                "Sans plan.",
            )
            .expect("set");
        let plan = env
            .agent(&agent.id)
            .steps
            .into_iter()
            .find(|step| step.brick_id == "plan")
            .expect("plan");
        assert_eq!((plan.state, plan.effort), (StepState::Skipped, Some(Effort::High)));
    }
}

mod changing_a_workflow_in_flight {
    use super::*;

    #[tokio::test]
    async fn replaces_what_has_not_started_keeps_the_history_and_shows_the_change_in_the_chat() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service
            .set_workflow(
                &agent.id,
                &planned(&["implementation", "tests", "review", "ship"]),
                "Petit correctif : sans plan.",
            )
            .expect("set");
        assert_eq!(
            env.path(&agent.id),
            [
                "qualification:current",
                "plan:skipped",
                "correction:skipped",
                "implementation:upcoming",
                "tests:upcoming",
                "review:upcoming",
                "ship:upcoming"
            ]
        );
        let message = env.last_message();
        assert_eq!(
            (message.kind, message.text.as_str()),
            (MessageKind::Workflow, "Petit correctif : sans plan.")
        );
        assert_eq!(env.terminals.count(), 1);
        assert_eq!(
            refusal(env.service.set_workflow(&agent.id, &planned(&["tests"]), "x")),
            "parcours refusé : tests doit venir après implementation ou correction"
        );
    }

    #[tokio::test]
    async fn survives_a_change_made_while_the_next_step_is_waiting_for_its_session() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service
            .complete_step(&agent.id, env.fields_for("qualification", &[]))
            .await
            .expect("complete");
        env.service
            .set_workflow(
                &agent.id,
                &planned(&["implementation", "tests", "review", "ship"]),
                "Sans plan.",
            )
            .expect("set");
        settle().await;
        let changed = env.agent(&agent.id);
        assert_eq!(
            (changed.status, changed.step_id.as_str()),
            (AgentStatus::Working, "implementation")
        );
        assert_eq!(env.terminals.count(), 2);
        assert!(env.messages().iter().all(|message| message.kind != MessageKind::Text));
    }

    #[tokio::test]
    async fn gives_new_steps_to_a_delivered_agent_and_reopens_it() {
        let env = Env::new();
        git(&env.repo, &["branch", "fix/PROJ-224/mrBranch"]);
        let input = CreateAgentInput {
            steps: Some(planned(&["review-mr"])),
            mr_url: Some("https://gitlab.example/mr/9".to_owned()),
            branch: Some("fix/PROJ-224/mrBranch".to_owned()),
            ..env.launch_input()
        };
        let agent = env.launch(input).await;
        env.close_step(&agent.id).await;
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        // A merge request the agent was given to read is not one it opened.
        assert_eq!(
            env.last_message().text,
            "PROJ-224 est terminé et attend votre relecture."
        );
        assert!(env.card_of(MessageKind::Delivered).merge_requests.is_empty());
        let steps = planned(&["correction", "tests", "review", "ship"]);
        env.service
            .set_workflow(&agent.id, &steps, "L'utilisateur demande de corriger les retours.")
            .expect("set");
        let reopened = env.agent(&agent.id);
        assert_eq!(
            (reopened.status, reopened.step_id.as_str()),
            (AgentStatus::Working, "correction")
        );
        assert_eq!(env.terminals.last().arg("--model"), Some("sonnet"));
    }

    #[tokio::test]
    async fn opens_the_session_of_a_new_step_given_to_a_delivered_agent_reopened_to_talk() {
        let env = Env::new();
        let agent = env.launch_with(&["tache"]).await;
        env.close_step(&agent.id).await;
        env.service
            .resume(&agent.id, Some("Une question.".to_owned()))
            .expect("resume");
        let talking = env.terminals.count();
        env.service
            .set_workflow(&agent.id, &planned(&["rapport"]), "Écrire le rapport.")
            .expect("set");
        tokio::time::sleep(Duration::from_millis(500)).await;
        settle().await;
        assert_eq!(env.terminals.count(), talking + 1);
        let session = env.terminals.last();
        assert_eq!(session.arg("--model"), Some("haiku"));
        assert_eq!(
            env.agent(&agent.id).live_session_id.as_deref(),
            session.arg("--session-id")
        );
    }
}

mod validating_a_plan {
    use super::*;

    /// An agent whose plan waits for the user.
    async fn submitted(env: &Env) -> AgentRecord {
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "plan").await;
        submit(env, &agent.id, "## Approche").await;
        env.agent(&agent.id)
    }

    async fn submit(env: &Env, agent_id: &str, plan: &str) -> String {
        env.service
            .complete_step(agent_id, env.fields_for("plan", &[("goal", plan)]))
            .await
            .expect("submission")
    }

    async fn decide(env: &Env, agent_id: &str, input: PlanDecisionInput) -> Result<()> {
        let result = env.service.decide_plan(agent_id, input).await;
        settle().await;
        result
    }

    fn changes(comment: &str) -> PlanDecision {
        PlanDecision::RequestChanges {
            comment: comment.to_owned(),
        }
    }

    fn pending_plan(env: &Env, agent_id: &str) -> Option<PendingPlanView> {
        to_agent_view(&env.agent(agent_id), &env.catalogue()).pending_plan
    }

    /// What was typed into the agent's latest session.
    fn typed(env: &Env) -> String {
        env.terminals.last().written()
    }

    #[tokio::test]
    async fn tells_the_planning_agent_to_submit_its_plan_through_complete_step() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "plan").await;
        let brief = env.service.next_step(&agent.id).expect("brief");
        assert!(brief.contains("Submit the plan with complete_step"), "{brief}");
        assert!(!brief.contains("ask_user"), "{brief}");
    }

    #[tokio::test]
    async fn keeps_the_submitted_plan_for_the_user_instead_of_closing_the_step() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "plan").await;
        let reply = submit(&env, &agent.id, "## Approche").await;
        assert!(reply.starts_with("Plan submitted to the user in the interface. End your turn now"));

        let waiting = env.agent(&agent.id);
        assert_eq!(
            (
                waiting.step_id.as_str(),
                waiting.status,
                waiting.status_reason.as_deref()
            ),
            ("plan", AgentStatus::Waiting, Some("Plan à valider"))
        );
        assert!(waiting.waiting_since.is_some() && waiting.live_session_id.is_some());
        let plan = pending_plan(&env, &agent.id).expect("pending plan");
        assert_eq!((plan.step_name.as_str(), plan.version), ("Plan", 1));
        let names: Vec<&str> = plan.fields.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(names, ["goal", "steps", "choices", "notes"]);
        assert_eq!(plan.fields[0].text, "## Approche");
        let message = env.last_message();
        assert_eq!(message.text, "Le plan de PROJ-224 attend votre validation.");
        assert_eq!(env.card_of(MessageKind::Plan).ticket_ref.as_deref(), Some("PROJ-224"));
        // It is decided on its card: nothing sends the user to the session.
        assert_eq!(message.actions, []);

        let again = refusal(env.service.complete_step(&agent.id, env.fields_for("plan", &[])).await);
        assert_eq!(
            again,
            "ton plan attend la décision de l'utilisateur dans l'interface : termine ton tour"
        );
        assert_eq!(pending_plan(&env, &agent.id).map(|plan| plan.version), Some(1));
    }

    #[tokio::test]
    async fn refuses_to_force_a_step_while_a_plan_waits_for_the_user() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "plan").await;
        submit(&env, &agent.id, "## Approche").await;
        let message = refusal(env.service.skip_step(&agent.id).await);
        assert!(message.contains("attend la décision de l'utilisateur"), "{message}");
        assert_eq!(pending_plan(&env, &agent.id).map(|plan| plan.version), Some(1));
    }

    #[tokio::test]
    async fn lets_an_agent_end_its_turn_and_stay_idle_while_its_plan_waits() {
        let env = Env::new();
        let agent = submitted(&env).await;
        let mut wakeups = env.wakeups();
        assert_eq!(env.service.on_stop(&agent.id, &json!({})).expect("stop"), None);
        env.service.on_idle(&agent.id).expect("idle");
        env.clock.advance_minutes(600);
        assert!(env.service.supervise().expect("supervise").is_empty());
        assert!(wakeups.try_recv().is_err());
        assert!(pending_plan(&env, &agent.id).is_some());
    }

    #[tokio::test]
    async fn delivers_the_work_when_the_approved_plan_was_the_last_step() {
        let env = Env::new();
        let agent = env.launch_with(&["qualification", "plan"]).await;
        env.walk_to(&agent.id, "plan").await;
        submit(&env, &agent.id, "## Approche").await;
        let sessions = env.terminals.count();
        env.approve_plan(&agent.id).await;
        settle().await;
        let done = env.agent(&agent.id);
        assert_eq!((done.status, done.live_session_id), (AgentStatus::Done, None));
        assert_eq!(done.steps[1].state, StepState::Done);
        assert_eq!(env.terminals.count(), sessions);
    }

    #[tokio::test]
    async fn replaces_the_live_planning_session_with_one_for_a_next_step_that_does_not_share_it() {
        let env = Env::new();
        let agent = submitted(&env).await;
        let planning = env.terminals.last();
        env.approve_plan(&agent.id).await;
        settle().await;
        assert!(planning.is_killed());
        assert!(!planning.written().contains("approved your plan"));
        let moved = env.agent(&agent.id);
        assert!(moved.live_session_id.is_some() && moved.live_session_id != agent.live_session_id);
    }

    #[tokio::test]
    async fn takes_only_one_of_two_decisions_made_at_the_same_time() {
        let env = Env::new();
        let agent = submitted(&env).await;
        let approve = env.plan_decision(&agent.id, PlanDecision::Approve);
        let send_back = env.plan_decision(&agent.id, changes("Plus court."));
        let (first, second) = tokio::join!(
            env.service.decide_plan(&agent.id, approve),
            env.service.decide_plan(&agent.id, send_back)
        );
        first.expect("approve");
        assert_eq!(refusal(second), "aucun plan de PROJ-224 n'attend de décision");
        assert_eq!(env.agent(&agent.id).step_id, "implementation");
    }

    #[tokio::test]
    async fn keeps_the_plan_waiting_when_its_approval_cannot_move_the_agent_on() {
        let env = Env::new();
        let custom = env.home.join("bricks/relecture.yml");
        let source = std::fs::read_to_string(env.home.join("bricks/rapport.yml")).expect("brick");
        std::fs::write(&custom, source.replace("id: rapport", "id: relecture")).expect("add");
        let agent = env.launch_with(&["qualification", "plan", "relecture"]).await;
        env.walk_to(&agent.id, "plan").await;
        submit(&env, &agent.id, "## Approche").await;
        std::fs::remove_file(&custom).expect("remove");

        let input = env.plan_decision(&agent.id, PlanDecision::Approve);
        let refused = decide(&env, &agent.id, input.clone())
            .await
            .expect_err("refused")
            .to_string();
        assert!(refused.contains("relecture"), "{refused}");
        let waiting = env.agent(&agent.id);
        assert_eq!(
            (waiting.step_id.as_str(), waiting.status),
            ("plan", AgentStatus::Waiting)
        );
        assert_eq!(
            pending_plan(&env, &agent.id).map(|plan| plan.version),
            Some(input.version)
        );
    }

    #[tokio::test]
    async fn notifies_the_user_in_the_language_he_picked() {
        let env = Env::new();
        env.service
            .set_language(crate::language::Language::En)
            .expect("language");
        let agent = submitted(&env).await;
        assert_eq!(agent.status_reason.as_deref(), Some("Plan to validate"));
        let text = "The plan of PROJ-224 waits for your validation.";
        assert_eq!(env.last_message().text, text);
        assert!(env.notifier.sent().iter().any(|body| body == text));
        let empty = env.plan_decision(&agent.id, changes(""));
        assert_eq!(
            refusal(decide(&env, &agent.id, empty).await),
            "say what the agent must change in its plan"
        );
    }

    #[tokio::test]
    async fn closes_the_step_on_approval_and_briefs_the_session_that_carries_on() {
        let env = Env::new();
        let brick = env.home.join("bricks/implementation.yml");
        let source = std::fs::read_to_string(&brick).expect("brick");
        let shared = source.replace("model: sonnet\nsession: build", "model: opus\nsession: cadrage");
        std::fs::write(&brick, shared).expect("edit");
        let agent = submitted(&env).await;
        let sessions = env.terminals.count();
        env.clock.advance_minutes(90);

        let input = env.plan_decision(&agent.id, PlanDecision::Approve);
        decide(&env, &agent.id, input).await.expect("approve");
        tokio::time::sleep(PASTE_SUBMIT_DELAY).await;

        let moved = env.agent(&agent.id);
        assert_eq!(
            (moved.step_id.as_str(), moved.status),
            ("implementation", AgentStatus::Working)
        );
        assert_eq!(moved.live_session_id, agent.live_session_id);
        assert_eq!(env.terminals.count(), sessions);
        assert!(typed(&env).contains("The user approved your plan. Step Plan closed."));
        let plan = &moved.steps[1];
        assert_eq!((plan.state, plan.wait_ms), (StepState::Done, 90 * 60_000));
        assert_eq!(
            plan.output
                .as_ref()
                .and_then(|output| output.get("goal"))
                .map(String::as_str),
            Some("## Approche")
        );
        assert!(pending_plan(&env, &agent.id).is_none());
    }

    #[tokio::test]
    async fn opens_the_next_step_on_approval_of_a_plan_whose_session_a_restart_closed() {
        let env = Env::new();
        let agent = submitted(&env).await;
        env.service.shutdown();
        env.service.recover_after_restart().expect("recover");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Waiting);
        assert!(pending_plan(&env, &agent.id).is_some());

        let input = env.plan_decision(&agent.id, PlanDecision::Approve);
        decide(&env, &agent.id, input).await.expect("approve");

        let moved = env.agent(&agent.id);
        assert_eq!(
            (moved.step_id.as_str(), moved.status),
            ("implementation", AgentStatus::Working)
        );
        assert!(moved.live_session_id.is_some());
        assert_eq!(env.terminals.last().arg("--model"), Some("sonnet"));
    }

    #[tokio::test]
    async fn sends_the_comment_of_the_user_to_a_reopened_session_and_takes_a_new_version() {
        let env = Env::new();
        let agent = submitted(&env).await;
        env.service.close(&agent.id).expect("close");

        let empty = env.plan_decision(&agent.id, changes("  \n "));
        assert_eq!(
            refusal(decide(&env, &agent.id, empty).await),
            "indiquez ce que l'agent doit changer dans son plan"
        );
        assert!(pending_plan(&env, &agent.id).is_some());

        env.clock.advance_minutes(5);
        let input = env.plan_decision(&agent.id, changes("Ajoute un test."));
        decide(&env, &agent.id, input).await.expect("request changes");

        let back = env.agent(&agent.id);
        assert_eq!(
            (back.step_id.as_str(), back.status, back.step_wait_ms),
            ("plan", AgentStatus::Working, 5 * 60_000)
        );
        assert!(back.live_session_id.is_some() && pending_plan(&env, &agent.id).is_none());
        assert_eq!(env.terminals.last().prompt(), PENDING_MESSAGE_PROMPT);
        let brief = env.service.on_session_start(&agent.id).expect("start");
        assert!(brief.contains("The user requests changes to your plan: Ajoute un test."));

        submit(&env, &agent.id, "## Nouvelle approche").await;
        let plan = pending_plan(&env, &agent.id).expect("new version");
        assert_eq!(
            (plan.version, plan.fields[0].text.as_str()),
            (2, "## Nouvelle approche")
        );
    }

    #[tokio::test]
    async fn refuses_a_decision_about_a_plan_that_no_longer_waits_for_it() {
        let env = Env::new();
        let agent = submitted(&env).await;
        let first = env.plan_decision(&agent.id, PlanDecision::Approve);
        let replaced = "ce plan a été remplacé : lisez la version affichée avant de décider";
        let nothing = "aucun plan de PROJ-224 n'attend de décision";

        let other_step = PlanDecisionInput {
            step_id: "another".to_owned(),
            ..first.clone()
        };
        assert_eq!(refusal(decide(&env, &agent.id, other_step).await), replaced);

        let input = env.plan_decision(&agent.id, changes("Plus court."));
        decide(&env, &agent.id, input).await.expect("request changes");
        assert_eq!(refusal(decide(&env, &agent.id, first.clone()).await), nothing);

        submit(&env, &agent.id, "## Version 2").await;
        assert_eq!(refusal(decide(&env, &agent.id, first).await), replaced);

        let second = env.plan_decision(&agent.id, PlanDecision::Approve);
        decide(&env, &agent.id, second.clone()).await.expect("approve");
        assert_eq!(refusal(decide(&env, &agent.id, second).await), nothing);
        assert_eq!(env.agent(&agent.id).step_id, "implementation");
    }

    #[tokio::test]
    async fn refuses_a_decision_once_the_agent_was_stopped_archived_or_moved() {
        for outcome in ["stopped", "archived", "moved"] {
            let env = Env::new();
            let agent = submitted(&env).await;
            let input = env.plan_decision(&agent.id, PlanDecision::Approve);
            let expected = match outcome {
                "stopped" => {
                    env.service.stop(&agent.id, "pause").expect("stop");
                    "aucun plan de PROJ-224 n'attend de décision"
                }
                "archived" => {
                    env.service.archive(&agent.id).expect("archive");
                    "PROJ-224 est archivé"
                }
                _ => {
                    env.service
                        .jump_to(&agent.id, &planned(&["implementation"]), "Sans plan.")
                        .expect("jump");
                    "aucun plan de PROJ-224 n'attend de décision"
                }
            };
            assert_eq!(refusal(decide(&env, &agent.id, input).await), expected, "{outcome}");
            assert!(pending_plan(&env, &agent.id).is_none(), "{outcome}");
            assert!(
                env.agent(&agent.id)
                    .steps
                    .iter()
                    .all(|step| step.brick_id != "plan" || step.state != StepState::Done),
                "{outcome}"
            );
        }
    }

    #[tokio::test]
    async fn withdraws_the_plan_once_the_agent_is_back_to_work_without_a_decision() {
        for cause in ["terminal", "message", "restart", "block"] {
            let env = Env::new();
            let agent = submitted(&env).await;
            let input = env.plan_decision(&agent.id, PlanDecision::Approve);
            match cause {
                // The prompt Atlas started the session with is not the user typing.
                "terminal" => {
                    let atlas_prompt = env.terminals.last().prompt().to_owned();
                    env.service
                        .on_user_prompt(&agent.id, Some(&atlas_prompt))
                        .expect("atlas prompt");
                    assert!(pending_plan(&env, &agent.id).is_some());
                    env.service
                        .on_user_prompt(&agent.id, Some("Et les tests ?"))
                        .expect("typed");
                }
                "message" => {
                    env.service.send_to_agent(&agent.id, "Pense aux tests.").expect("send");
                }
                "restart" => {
                    env.service.restart(&agent.id).expect("restart");
                }
                _ => {
                    env.service.block(&agent.id, "accès manquant").expect("block");
                }
            }
            settle().await;
            assert!(pending_plan(&env, &agent.id).is_none(), "{cause}");
            assert!(decide(&env, &agent.id, input).await.is_err(), "{cause}");
            submit(&env, &agent.id, "## Version 2").await;
            assert_eq!(
                pending_plan(&env, &agent.id).map(|plan| plan.version),
                Some(2),
                "{cause}"
            );
        }
    }

    #[tokio::test]
    async fn takes_the_plan_of_an_agent_that_first_asked_the_user_in_the_terminal() {
        // What a plan brick the user edited still asks for.
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "plan").await;
        env.service.ask_user(&agent.id, "Plan ok ?").expect("ask");
        env.service.on_user_prompt(&agent.id, Some("Oui.")).expect("answer");
        submit(&env, &agent.id, "## Approche").await;
        assert!(pending_plan(&env, &agent.id).is_some());
        env.approve_plan(&agent.id).await;
        assert_eq!(env.agent(&agent.id).step_id, "implementation");
    }
}

mod waiting_for_the_user {
    use super::*;

    #[tokio::test]
    async fn warns_the_user_without_relaying_the_question_once_and_resumes_on_the_next_prompt() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let reply = env.service.ask_user(&agent.id, "Quel délai de relance ?").expect("ask");
        assert!(reply.starts_with("The user sees your question on a card"));
        let waiting = env.agent(&agent.id);
        assert_eq!(
            (waiting.status, waiting.status_reason.as_deref()),
            (AgentStatus::Waiting, Some("Quel délai de relance ?"))
        );
        assert_eq!(waiting.waiting_since.as_deref(), Some("2026-01-01T10:00:00.000Z"));
        assert_eq!(
            env.card_of(MessageKind::Question).ticket_ref.as_deref(),
            Some("PROJ-224")
        );
        assert_eq!(
            env.last_message().text,
            "L'agent qui travaille sur PROJ-224 a besoin de votre aide."
        );
        let messages_before = env.messages().len();

        env.clock.advance_minutes(2);
        env.service.ask_user(&agent.id, "Autre question").expect("ask again");
        assert_eq!(env.messages().len(), messages_before);
        assert_eq!(
            env.agent(&agent.id).waiting_since.as_deref(),
            Some("2026-01-01T10:00:00.000Z")
        );

        env.clock.advance_minutes(3);
        env.service.on_user_prompt(&agent.id, Some("7 jours")).expect("answer");
        let resumed = env.agent(&agent.id);
        assert_eq!(
            (resumed.status, resumed.status_reason, resumed.waiting_since),
            (AgentStatus::Working, None, None)
        );
        assert_eq!(resumed.step_wait_ms, 5 * 60_000);
    }

    #[tokio::test]
    async fn counts_the_wait_of_a_step_closed_while_the_agent_is_blocked() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.block(&agent.id, "accès manquant").expect("block");
        env.clock.advance_minutes(4);
        env.close_step(&agent.id).await;
        assert_eq!(env.agent(&agent.id).steps[0].wait_ms, 4 * 60_000);
    }

    #[tokio::test]
    async fn does_not_mistake_the_prompt_atlas_starts_a_session_with_for_the_user_answering() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.ask_user(&agent.id, "Question").expect("ask");
        let launch_prompt = env.terminals.last().prompt().to_owned();
        env.service
            .on_user_prompt(&agent.id, Some(&format!("  {launch_prompt}\n")))
            .expect("atlas prompt");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Waiting);
        // Typed again, it is the user's own.
        env.service
            .on_user_prompt(&agent.id, Some(&launch_prompt))
            .expect("user prompt");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
    }

    #[tokio::test]
    async fn refuses_to_close_a_step_while_the_user_has_not_answered() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.ask_user(&agent.id, "Question").expect("ask");
        let message = refusal(
            env.service
                .complete_step(&agent.id, env.fields_for("qualification", &[]))
                .await,
        );
        assert!(message.starts_with("tu as posé une question à l'utilisateur avec ask_user"));
    }

    #[tokio::test]
    async fn marks_a_declared_block_and_warns_the_user() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.block(&agent.id, "accès refusé au registre").expect("block");
        let blocked = env.agent(&agent.id);
        assert_eq!(
            (blocked.status, blocked.status_reason.as_deref()),
            (AgentStatus::Blocked, Some("accès refusé au registre"))
        );
        assert_eq!(
            env.last_message().text,
            "L'agent qui travaille sur PROJ-224 est bloqué et a besoin de votre aide."
        );
        assert_eq!(
            env.card_of(MessageKind::Blocked).ticket_ref.as_deref(),
            Some("PROJ-224")
        );
        assert_eq!(env.notifier.sent().len(), 1);
    }

    #[tokio::test]
    async fn refuses_to_block_an_agent_whose_work_is_delivered() {
        let env = Env::new();
        let agent = env.launch_with(&["rapport"]).await;
        env.close_step(&agent.id).await;
        assert_eq!(
            refusal(env.service.block(&agent.id, "trop tard")),
            "le travail est déjà livré"
        );
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
    }
}

mod keeping_awake {
    use atlas_link::settings::ON;

    use super::*;
    use crate::contract::{SettingInput, SettingScope};

    fn set(env: &Env, key: &str, value: &str) {
        let input = SettingInput {
            key: key.to_owned(),
            value: Some(value.to_owned()),
            scope: SettingScope::Everywhere,
        };
        env.service.set_setting(&input).expect("setting");
    }

    #[tokio::test]
    async fn is_wanted_as_the_user_chose_and_never_before_he_did() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let is_wanted = |is_thread_busy| env.service.should_keep_awake(is_thread_busy).expect("answer");
        assert!(!is_wanted(true), "off until the user chooses");

        set(&env, KEEP_AWAKE, MANUAL);
        assert!(!is_wanted(true), "manual never starts by itself");
        set(&env, KEEP_AWAKE_NOW, ON);
        assert!(is_wanted(false));

        set(&env, KEEP_AWAKE, AUTO);
        assert!(is_wanted(false), "an agent is not done");
        env.service.archive(&agent.id).expect("archive");
        assert!(!is_wanted(false), "nothing runs, whatever the button said");
        assert!(is_wanted(true), "a session answers");
    }

    #[tokio::test]
    async fn tells_the_clients_only_when_the_machine_starts_or_stops_being_kept_awake() {
        let env = Env::new();
        let mut events = env.service.subscribe();
        assert!(!env.service.is_keeping_awake());
        env.service.set_keeping_awake(true);
        env.service.set_keeping_awake(true);
        assert!(env.service.is_keeping_awake());
        env.service.set_keeping_awake(false);
        assert!(matches!(events.try_recv(), Ok(Event::KeepingAwake(true))));
        assert!(matches!(events.try_recv(), Ok(Event::KeepingAwake(false))));
        assert!(events.try_recv().is_err());
    }
}

mod the_stop_hook {
    use super::*;

    #[tokio::test]
    async fn sends_a_working_agent_back_to_its_step_a_limited_number_of_times() {
        let env = Env::new();
        let agent = env.launch_default().await;
        for _ in 0..3 {
            assert!(
                env.service
                    .on_stop(&agent.id, &json!({}))
                    .expect("stop")
                    .expect("refused")
                    .starts_with("Your Atlas step is not closed")
            );
        }
        assert_eq!(env.service.on_stop(&agent.id, &json!({})).expect("stop"), None);
        // Any sign of progress gives the agent its chances back.
        env.service.next_step(&agent.id).expect("brief");
        assert!(env.service.on_stop(&agent.id, &json!({})).expect("stop").is_some());
    }

    #[tokio::test]
    async fn lets_an_agent_stop_to_wait_for_its_background_tasks() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let waiting = json!({ "background_tasks": [
            { "id": "t1", "type": "subagent", "status": "running", "agent_type": "minos" },
            { "id": "t2", "type": "shell", "status": "completed", "command": "cargo test" },
        ] });
        for _ in 0..5 {
            assert_eq!(env.service.on_stop(&agent.id, &waiting).expect("stop"), None);
        }
        assert_eq!(env.agent(&agent.id).stop_blocks, 0);
        // Once they are all finished, the turn that ends leaves the step open again.
        let finished = json!({ "background_tasks": [{ "id": "t1", "type": "subagent", "status": "completed" }] });
        assert!(env.service.on_stop(&agent.id, &finished).expect("stop").is_some());
    }

    #[tokio::test]
    async fn lets_a_waiting_agent_stop() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.ask_user(&agent.id, "Question").expect("ask");
        assert_eq!(env.service.on_stop(&agent.id, &json!({})).expect("stop"), None);
    }
}

mod sessions {
    use super::*;

    #[tokio::test]
    async fn restarts_the_current_step_in_a_fresh_session() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let first = env.terminals.last();
        env.service.restart(&agent.id).expect("restart");
        assert!(first.is_killed());
        let fresh = env.terminals.last();
        assert_eq!(fresh.arg("--resume"), None);
        assert_ne!(fresh.arg("--session-id"), first.arg("--session-id"));
        assert!(
            fresh
                .prompt()
                .starts_with("You are an Atlas agent in charge of PROJ-224")
        );
        assert_eq!(
            env.agent(&agent.id).live_session_id.as_deref(),
            fresh.arg("--session-id")
        );
        // The end of the session Atlas closed does not take the new one down with it.
        tick().await;
        assert!(env.service.has_live_session(&agent.id));
    }

    #[tokio::test]
    async fn shows_stopped_an_agent_at_work_whose_session_the_user_closes() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.close(&agent.id).expect("close");
        let closed = env.agent(&agent.id);
        assert_eq!(closed.status, AgentStatus::Blocked);
        assert!(
            closed
                .status_reason
                .expect("reason")
                .starts_with("session fermée à votre demande")
        );
        env.service.resume(&agent.id, None).expect("resume");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
    }

    #[tokio::test]
    async fn shows_a_delivered_agent_at_work_while_it_is_asked_something_then_delivered_again() {
        let env = Env::new();
        let agent = env.launch_with(&["tache"]).await;
        env.close_step(&agent.id).await;
        env.service.send_to_agent(&agent.id, "Une question.").expect("send");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
        assert_eq!(
            refusal(env.service.block(&agent.id, "rien")),
            "le travail est déjà livré"
        );
        assert_eq!(env.service.on_stop(&agent.id, &json!({})).expect("stop"), None);
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);

        // Its session still open: the orchestrator writes in it, then the user types in it.
        env.service.send_to_agent(&agent.id, "Encore une.").expect("send");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
        env.service.on_stop(&agent.id, &json!({})).expect("stop");
        env.service
            .on_user_prompt(&agent.id, Some("Et celle-ci ?"))
            .expect("prompt");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
        env.service.close(&agent.id).expect("close");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);

        env.service.resume(&agent.id, None).expect("resume");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
        // A server left running, then a turn the user interrupted, which no Stop hook ends.
        let server = json!({ "background_tasks": [{ "id": "t1", "type": "shell", "status": "running" }] });
        assert_eq!(env.service.on_stop(&agent.id, &server).expect("stop"), None);
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        env.service.on_user_prompt(&agent.id, Some("Attends.")).expect("prompt");
        env.service.on_idle(&agent.id).expect("idle");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);

        env.service
            .on_user_prompt(&agent.id, Some("Reprends."))
            .expect("prompt");
        env.service.stop(&agent.id, "assez").expect("stop");
        let stopped = env.agent(&agent.id);
        assert_eq!((stopped.status, stopped.status_reason), (AgentStatus::Done, None));
        assert!(!env.service.has_live_session(&agent.id));
    }

    #[tokio::test]
    async fn reopens_the_last_session_of_a_delivered_agent() {
        let env = Env::new();
        let agent = env.launch_with(&["tache"]).await;
        env.close_step(&agent.id).await;
        env.service
            .resume(&agent.id, Some("Une question de l'utilisateur.".to_owned()))
            .expect("resume");
        let reopened = env.terminals.last();
        assert_eq!(reopened.arg("--resume"), agent.live_session_id.as_deref());
        assert_eq!(reopened.prompt(), PENDING_MESSAGE_PROMPT);
        let brief = env.service.on_session_start(&agent.id).expect("brief");
        assert!(
            brief.ends_with("sent while your session was closed:\nUne question de l'utilisateur."),
            "{brief}"
        );
        assert!(
            !env.service
                .on_session_start(&agent.id)
                .expect("again")
                .contains("Une question")
        );
        assert_eq!(
            refusal(env.service.restart(&agent.id)),
            "PROJ-224 est livré : rouvre sa session avec resume_agent"
        );
    }

    #[tokio::test]
    async fn shows_the_orchestrator_the_command_line_and_the_screen_of_an_open_session() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let session = env.terminals.last();
        session.print("ligne 1\r\nlig");
        session.print("ne 2 \u{1b}[32mverte\u{1b}[0m\r\n");
        tick().await;
        let (command_line, screen) = env.service.read_terminal(&agent.id, 10).expect("screen");
        assert!(
            command_line.starts_with("claude --session-id ")
                && command_line.contains(" -- 'You are an Atlas agent in charge of PROJ-224")
        );
        assert_eq!(screen, "ligne 1\nligne 2 verte");

        env.service.close(&agent.id).expect("close");
        assert_eq!(
            refusal(env.service.read_terminal(&agent.id, 10)),
            "PROJ-224 n'a pas de session ouverte : resume_agent la rouvre"
        );
    }

    #[tokio::test]
    async fn tells_the_clients_what_a_session_prints_whole_characters_only_then_its_end() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let mut events = env.service.subscribe_terminal();
        let session = env.terminals.last();
        let accent = "é".as_bytes();
        session.print("caf");
        // A character cut between two reads waits for its end.
        session.print_bytes(&accent[..1]);
        session.print_bytes(&accent[1..]);
        session.exit(Some(2));
        tick().await;
        let output = |data: &str| TerminalEvent::Output {
            agent_id: agent.id.clone(),
            data: data.to_owned(),
        };
        assert_eq!(events.recv().await.expect("output"), output("caf"));
        assert_eq!(events.recv().await.expect("output"), output("é"));
        assert_eq!(
            events.recv().await.expect("exit"),
            TerminalEvent::Exit {
                agent_id: agent.id.clone(),
                code: Some(2)
            }
        );
    }

    #[tokio::test]
    async fn redraws_the_screen_for_a_terminal_opened_later() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.terminals.last().print("déjà affiché\r\n");
        tick().await;
        let (screen, mut output) = env.service.attach_terminal(&agent.id).expect("attached");
        assert!(screen.contains("déjà affiché"));
        env.terminals.last().print("suite");
        tick().await;
        assert_eq!(
            output.recv().await.expect("output"),
            TerminalEvent::Output {
                agent_id: agent.id.clone(),
                data: "suite".to_owned()
            }
        );
        env.service.close(&agent.id).expect("close");
        assert!(env.service.attach_terminal(&agent.id).is_none());
    }

    #[tokio::test]
    async fn types_a_message_into_the_session_which_answers_an_agent_waiting_for_one() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.ask_user(&agent.id, "Question").expect("ask");
        env.service
            .send_to_agent(&agent.id, "Le délai est de\n7 jours.")
            .expect("send");
        let session = env.terminals.last();
        assert_eq!(session.written(), "\u{1b}[200~Le délai est de\n7 jours.\u{1b}[201~");
        tokio::time::sleep(PASTE_SUBMIT_DELAY + Duration::from_millis(100)).await;
        assert!(session.written().ends_with("\u{1b}[201~\r"));
        env.service
            .on_user_prompt(&agent.id, Some("Le délai est de\n7 jours."))
            .expect("prompt");
        let answered = env.agent(&agent.id);
        assert_eq!((answered.status, answered.waiting_since), (AgentStatus::Working, None));

        // Without an open session, the session reopens and gets the message as it starts, whole:
        // a command line would cut it at its line break. The agent waiting for it is answered too.
        env.service.ask_user(&agent.id, "Autre question").expect("ask");
        env.service.close(&agent.id).expect("close");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Waiting);
        env.service
            .send_to_agent(&agent.id, "Reprends\nle \"plan\".")
            .expect("send");
        assert_eq!(
            (env.terminals.count(), env.terminals.last().prompt()),
            (2, PENDING_MESSAGE_PROMPT)
        );
        let brief = env.service.on_session_start(&agent.id).expect("brief");
        assert!(brief.ends_with("closed:\nReprends\nle \"plan\"."), "{brief}");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
    }

    #[tokio::test]
    async fn keeps_a_message_from_ending_its_own_paste() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service
            .send_to_agent(&agent.id, "a\u{1b}[201~b\u{9b}201~c")
            .expect("send");
        let written = env.terminals.last().written();
        assert_eq!(written, "\u{1b}[200~a[201~b201~c\u{1b}[201~");
        assert_eq!(written.matches("\u{1b}[200~").count(), 1);
        assert_eq!(written.matches("\u{1b}[201~").count(), 1);
    }

    #[tokio::test]
    async fn pastes_accents_emojis_quotes_percents_newlines_and_tabs_unchanged() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let message = "é à ç 🙂 \"x\" 50% %PATH%\n\tfin";
        env.service.send_to_agent(&agent.id, message).expect("send");
        assert_eq!(
            env.terminals.last().written(),
            format!("\u{1b}[200~{message}\u{1b}[201~")
        );
    }

    #[tokio::test]
    async fn recognises_its_own_prompt_as_pasted_once_its_escapes_are_removed() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service
            .send_to_agent(&agent.id, "Voici\u{1b} la suite")
            .expect("send");
        // An agent waiting again: only a prompt Atlas did not send itself puts it back to work.
        env.service.ask_user(&agent.id, "Question").expect("ask");
        env.service
            .on_user_prompt(&agent.id, Some("Voici la suite"))
            .expect("echo");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Waiting);
        env.service
            .on_user_prompt(&agent.id, Some("Voici la suite"))
            .expect("typed");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
    }

    #[tokio::test]
    async fn removes_the_escapes_of_a_message_that_reopens_the_session() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.close(&agent.id).expect("close");
        env.service
            .send_to_agent(&agent.id, "Reprends\u{1b}\u{9b} ici")
            .expect("send");
        let brief = env.service.on_session_start(&agent.id).expect("brief");
        assert!(brief.ends_with("closed:\nReprends ici"), "{brief}");
    }

    #[tokio::test]
    async fn reports_once_a_session_that_waits_for_input_while_the_agent_should_work() {
        let env = Env::new();
        let mut wakeups = env.wakeups();
        let agent = env.launch_default().await;
        let idle = Wakeup::Anomaly(Anomaly::Idle {
            agent_id: agent.id.clone(),
        });
        env.service.on_idle(&agent.id).expect("idle");
        env.service.on_idle(&agent.id).expect("idle again");
        assert_eq!(wakeups.try_recv().ok(), Some(idle.clone()));
        assert!(wakeups.try_recv().is_err());
        // A tool call shows the agent at work again: the next silence is a new one.
        env.service.on_post_tool_use(&agent.id).expect("tool");
        env.service.on_idle(&agent.id).expect("idle");
        assert_eq!(wakeups.try_recv().ok(), Some(idle));
        // Waiting for the user is the expected kind of silence.
        env.service.on_post_tool_use(&agent.id).expect("tool");
        env.service.ask_user(&agent.id, "Question").expect("ask");
        env.service.on_idle(&agent.id).expect("idle");
        assert!(wakeups.try_recv().is_err());
    }

    #[tokio::test]
    async fn reports_a_session_that_dies_while_the_agent_works() {
        let env = Env::new();
        let mut wakeups = env.wakeups();
        let agent = env.launch_default().await;
        env.terminals.last().exit(Some(1));
        tick().await;
        assert_eq!(
            wakeups.try_recv().ok(),
            Some(Wakeup::Anomaly(Anomaly::SessionDied {
                agent_id: agent.id.clone(),
                exit_code: Some(1)
            }))
        );
        assert_eq!(env.agent(&agent.id).live_session_id, None);
        assert!(!env.service.has_live_session(&agent.id));
        let session = env.store.list_sessions(&agent.id).expect("sessions").remove(0);
        assert_eq!(session.outcome.as_deref(), Some("exited with code 1"));
    }

    #[tokio::test]
    async fn closes_what_the_store_believes_live_after_a_daemon_restart() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let waiting = env
            .launch(CreateAgentInput {
                ticket_ref: "PROJ-225".to_owned(),
                ..env.launch_input()
            })
            .await;
        env.service.ask_user(&waiting.id, "Quelle base ?").expect("ask");
        env.service.recover_after_restart().expect("recover");
        let stopped = env.agent(&agent.id);
        assert_eq!(stopped.live_session_id, None);
        assert_eq!(stopped.status, AgentStatus::Blocked);
        assert!(stopped.status_reason.expect("reason").starts_with("Atlas a redémarré"));
        let session = env.store.list_sessions(&agent.id).expect("sessions").remove(0);
        assert_eq!(session.outcome.as_deref(), Some("daemon restarted"));
        // An agent that waited for the user still does: his answer reopens its session.
        assert_eq!(env.agent(&waiting.id).status, AgentStatus::Waiting);
    }

    #[tokio::test]
    async fn shows_stopped_an_agent_a_clean_stop_left_at_work() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.shutdown();
        env.service.recover_after_restart().expect("recover");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Blocked);
        let resumed = env.service.resume(&agent.id, None).expect("resume");
        assert_eq!((resumed.status, resumed.status_reason), (AgentStatus::Working, None));
    }

    #[tokio::test]
    async fn closes_every_session_when_the_daemon_stops() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.shutdown();
        assert!(env.terminals.last().is_killed());
        assert_eq!(
            env.store.list_sessions(&agent.id).expect("sessions")[0]
                .outcome
                .as_deref(),
            Some("daemon stopped")
        );
    }
}

mod work_that_spans_two_repositories {
    use super::*;

    /// A second declared project, `web`, next to the one agents are launched in.
    async fn with_second_project(env: &Env) -> String {
        let web = env.repo.parent().expect("repos").join("web-front");
        init_repository(&web);
        let input = RepoInput {
            name: "web".to_owned(),
            path: web.to_string_lossy().into_owned(),
            ..RepoInput::default()
        };
        env.service.projects().add(input).await.expect("project").path
    }

    #[tokio::test]
    async fn opens_a_folder_in_a_declared_project_on_the_same_branch_and_says_so_in_the_chat() {
        let env = Env::new();
        let web_path = with_second_project(&env).await;
        let agent = env.launch_default().await;
        // The folder name of the repository is enough to name the project.
        let reply = env
            .service
            .request_repo(&agent.id, "Web Front", "adapter le formulaire")
            .await
            .expect("reply");
        let workspace = env.agent(&agent.id).workspaces.remove(0);
        assert_eq!(
            (workspace.repo_name.as_str(), workspace.repo_path.as_str()),
            ("web", web_path.as_str())
        );
        assert_eq!(
            (workspace.branch.as_str(), workspace.base_branch.as_str()),
            (DEFAULT_BRANCH, "main")
        );
        assert!(reply.starts_with(&format!(
            "Folder ready: {}, branch {DEFAULT_BRANCH} (base main).",
            workspace.worktree_path
        )));
        let message = env.last_message();
        assert_eq!(
            (message.kind, message.text.as_str()),
            (
                MessageKind::Decision,
                "Dépôt web ouvert à l'agent, à sa demande : adapter le formulaire"
            )
        );
        assert_eq!(
            env.service
                .request_repo(&agent.id, "web", "encore")
                .await
                .expect("again"),
            format!("You already work in this project: {}.", workspace.worktree_path)
        );
    }

    /// Declares the repository of the tests as the project `shop`, next to `web`.
    async fn with_both_projects(env: &Env) -> String {
        let input = RepoInput {
            name: "shop".to_owned(),
            path: env.repo_path(),
            setup: Some(Some("echo shop".to_owned())),
            ..RepoInput::default()
        };
        env.service.projects().add(input).await.expect("project");
        with_second_project(env).await
    }

    fn on_both(env: &Env) -> CreateAgentInput {
        CreateAgentInput {
            repo_path: None,
            repos: Some(ids(&["shop", "web"])),
            ..env.launch_input()
        }
    }

    fn worktrees_of(repo: &str) -> usize {
        git(Path::new(repo), &["worktree", "list"]).lines().count()
    }

    #[tokio::test]
    async fn launches_with_one_folder_per_repository_on_the_same_branch() {
        let env = Env::new();
        let web_path = with_both_projects(&env).await;
        env.service
            .projects()
            .set_setup("web", Some("echo web"))
            .expect("setup");
        let agent = env.launch(on_both(&env)).await;
        assert_eq!(agent.repo_path, env.repo_path());
        let [web] = agent.workspaces.as_slice() else {
            panic!("one second folder: {:?}", agent.workspaces);
        };
        assert_eq!(
            (web.repo_name.as_str(), web.branch.as_str(), web.base_branch.as_str()),
            ("web", DEFAULT_BRANCH, "main")
        );
        for folder in [&agent.worktree_path, &web.worktree_path] {
            assert_eq!(
                git(Path::new(folder), &["rev-parse", "--abbrev-ref", "HEAD"]),
                DEFAULT_BRANCH
            );
        }
        let state = read_json(&env.home.parent().expect("root").join("claude.json"));
        assert_eq!(state["projects"][web_path.as_str()]["hasTrustDialogAccepted"], true);
        assert_eq!(env.terminals.last().arg("--add-dir"), Some(web.worktree_path.as_str()));
        let installs: Vec<String> = env
            .service
            .setup_runs(&agent)
            .into_iter()
            .map(|run| run.folder)
            .collect();
        assert_eq!(installs.len(), 2);
        assert!(installs.contains(&agent.worktree_path) && installs.contains(&web.worktree_path));
        let card = env
            .messages()
            .into_iter()
            .find(|message| message.kind == MessageKind::Launch)
            .expect("card");
        assert_eq!(card.text, "Lancé avec le parcours par défaut.\nDépôts : shop, web");
    }

    #[tokio::test]
    async fn leaves_no_agent_and_no_folder_when_a_second_repository_cannot_open() {
        let env = Env::new();
        let web_path = with_both_projects(&env).await;
        // The branch of the work is the one checked out in the main folder of `web`.
        git(Path::new(&web_path), &["checkout", "--quiet", "-b", DEFAULT_BRANCH]);
        let message = refusal(env.service.launch(on_both(&env)).await);
        assert!(
            message.starts_with("préparation du dossier dans web impossible : "),
            "{message}"
        );
        assert!(env.store.list_agents(true).expect("agents").is_empty());
        assert_eq!(worktrees_of(&env.repo_path()), 1);
        assert_eq!(git(&env.repo, &["branch", "--list", DEFAULT_BRANCH]), "");
        assert_eq!(env.terminals.count(), 0);
    }

    #[tokio::test]
    async fn removes_the_second_folders_already_open_when_a_later_one_fails_and_keeps_an_existing_branch() {
        let env = Env::new();
        let web_path = with_both_projects(&env).await;
        git(Path::new(&web_path), &["branch", DEFAULT_BRANCH]);
        let api = env.repo.parent().expect("repos").join("api");
        init_repository(&api);
        git(&api, &["checkout", "--quiet", "-b", DEFAULT_BRANCH]);
        let input = RepoInput {
            name: "api".to_owned(),
            path: api.to_string_lossy().into_owned(),
            ..RepoInput::default()
        };
        env.service.projects().add(input).await.expect("project");
        let message = refusal(
            env.service
                .launch(CreateAgentInput {
                    repos: Some(ids(&["shop", "web", "api"])),
                    ..on_both(&env)
                })
                .await,
        );
        assert!(
            message.starts_with("préparation du dossier dans api impossible : "),
            "{message}"
        );
        assert!(env.store.list_agents(true).expect("agents").is_empty());
        assert_eq!(worktrees_of(&env.repo_path()), 1);
        assert_eq!(worktrees_of(&web_path), 1);
        // The branch was there before the launch: it is not Atlas's to delete.
        assert_ne!(git(Path::new(&web_path), &["branch", "--list", DEFAULT_BRANCH]), "");
    }

    #[tokio::test]
    async fn refuses_a_second_folder_another_agent_works_in_and_removes_the_ones_it_made() {
        let env = Env::new();
        let web_path = with_both_projects(&env).await;
        let first = env
            .launch(CreateAgentInput {
                ticket_ref: "PROJ-1".to_owned(),
                repo_path: Some(web_path.clone()),
                branch: Some(DEFAULT_BRANCH.to_owned()),
                base_branch: Some("main".to_owned()),
                ..env.launch_input()
            })
            .await;
        let message = refusal(env.service.launch(on_both(&env)).await);
        assert!(message.starts_with("PROJ-1 travaille déjà dans "), "{message}");
        assert_eq!(env.store.list_agents(true).expect("agents").len(), 1);
        assert_eq!(worktrees_of(&env.repo_path()), 1);
        assert_eq!(worktrees_of(&web_path), 2);
        assert!(Path::new(&first.worktree_path).exists());
    }

    #[tokio::test]
    async fn launches_without_a_branch_on_several_repositories_only_for_work_that_never_commits() {
        let env = Env::new();
        with_both_projects(&env).await;
        let committing = CreateAgentInput {
            steps: Some(planned(&["qualification", "implementation"])),
            mr_url: Some("https://gitlab.example/mr/9".to_owned()),
            ..on_both(&env)
        };
        assert_eq!(
            refusal(env.service.launch(committing).await),
            "ce parcours committe sur plusieurs dépôts : donne la branche de la merge request dans branch"
        );
        assert_eq!(worktrees_of(&env.repo_path()), 1);
        let reading_only = CreateAgentInput {
            steps: Some(planned(&["review-mr"])),
            mr_url: Some("https://gitlab.example/mr/9".to_owned()),
            ..on_both(&env)
        };
        let agent = env.launch(reading_only).await;
        assert_eq!((agent.branch.as_str(), agent.workspaces[0].branch.as_str()), ("", ""));
        assert_eq!(
            git(
                Path::new(&agent.workspaces[0].worktree_path),
                &["rev-parse", "--abbrev-ref", "HEAD"]
            ),
            "HEAD"
        );
    }

    /// A review of a merge request on both projects, then a committing step added along the way.
    async fn reviewing_both_then_asked_to_fix(env: &Env) -> AgentRecord {
        let agent = env
            .launch(CreateAgentInput {
                steps: Some(planned(&["review-mr"])),
                mr_url: Some("https://gitlab.example/mr/9".to_owned()),
                ..on_both(env)
            })
            .await;
        env.service
            .set_workflow(
                &agent.id,
                &planned(&["review-mr", "qualification", "implementation"]),
                "fix it",
            )
            .expect("workflow");
        env.agent(&agent.id)
    }

    #[tokio::test]
    async fn moves_every_folder_of_an_agent_without_a_branch_onto_the_one_it_found() {
        let env = Env::new();
        let web_path = with_both_projects(&env).await;
        git(&env.repo, &["branch", "fix/mr-branch"]);
        let before = reviewing_both_then_asked_to_fix(&env).await;
        env.service
            .work_on_branch(&before.id, "fix/mr-branch", None)
            .await
            .expect("moved");
        let agent = env.agent(&before.id);
        let [web] = agent.workspaces.as_slice() else {
            panic!("one second folder: {:?}", agent.workspaces);
        };
        for (folder, left) in [
            (&agent.worktree_path, &before.worktree_path),
            (&web.worktree_path, &before.workspaces[0].worktree_path),
        ] {
            assert_eq!(
                git(Path::new(folder), &["rev-parse", "--abbrev-ref", "HEAD"]),
                "fix/mr-branch"
            );
            assert!(!Path::new(left).exists(), "{left}");
        }
        assert_eq!(
            (agent.branch.as_str(), web.branch.as_str()),
            ("fix/mr-branch", "fix/mr-branch")
        );
        assert_eq!(worktrees_of(&env.repo_path()), 2);
        assert_eq!(worktrees_of(&web_path), 2);
    }

    #[tokio::test]
    async fn keeps_every_folder_of_an_agent_when_one_repository_cannot_follow_it() {
        let env = Env::new();
        let web_path = with_both_projects(&env).await;
        git(&env.repo, &["branch", "fix/mr-branch"]);
        git(Path::new(&web_path), &["checkout", "-b", "fix/mr-branch"]);
        let before = reviewing_both_then_asked_to_fix(&env).await;
        let message = refusal(env.service.work_on_branch(&before.id, "fix/mr-branch", None).await);
        assert!(
            message.starts_with("préparation du dossier dans web impossible : "),
            "{message}"
        );
        let agent = env.agent(&before.id);
        assert_eq!(
            (agent.branch, agent.worktree_path, agent.workspaces),
            (before.branch, before.worktree_path, before.workspaces)
        );
        assert_eq!(worktrees_of(&env.repo_path()), 2);
        assert_eq!(worktrees_of(&web_path), 2);
    }

    #[tokio::test]
    async fn carries_a_front_and_back_ticket_from_its_launch_to_two_followed_merge_requests() {
        const FRONT_MR: &str = "https://gitlab.com/team/front/-/merge_requests/1";
        const BACK_MR: &str = "https://gitlab.com/team/back/-/merge_requests/2";
        let env = Env::new();
        for name in ["front", "back"] {
            let path = env.repo.parent().expect("repos").join(name);
            init_repository(&path);
            let input = RepoInput {
                name: name.to_owned(),
                path: path.to_string_lossy().into_owned(),
                ..RepoInput::default()
            };
            env.service.projects().add(input).await.expect("project");
        }
        let agent = env
            .launch(CreateAgentInput {
                repo_path: None,
                repos: Some(ids(&["front", "back"])),
                ..env.launch_input()
            })
            .await;
        let folders = [agent.worktree_path.clone(), agent.workspaces[0].worktree_path.clone()];
        let listed = [
            format!(
                "Working folder (project front, main): {}, branch {DEFAULT_BRANCH} (base main)",
                folders[0]
            ),
            format!(
                "Working folder (project back): {}, branch {DEFAULT_BRANCH} (base main)",
                folders[1]
            ),
        ];
        let start = env.service.on_session_start(&agent.id).expect("session start");
        let brief = env.service.next_step(&agent.id).expect("brief");
        for line in &listed {
            assert!(start.contains(line) && brief.contains(line), "{start}\n{brief}");
        }

        env.walk_to(&agent.id, "implementation").await;
        for folder in &folders {
            let draft = Path::new(folder).join("change.txt");
            std::fs::write(&draft, "work").expect("draft");
            let message = refusal(
                env.service
                    .complete_step(&agent.id, env.fields_for("implementation", &[]))
                    .await,
            );
            assert!(
                message.starts_with(&format!("git status n'est pas propre dans {folder} :")),
                "{message}"
            );
            git(Path::new(folder), &["add", "change.txt"]);
            git(Path::new(folder), &["commit", "--quiet", "-m", "change"]);
        }

        env.walk_to(&agent.id, "review").await;
        let command = env.terminals.last().prompt().to_owned();
        assert!(folders.iter().all(|folder| command.contains(folder)), "{command}");

        env.walk_to(&agent.id, "ship").await;
        let input = env.fields_for("ship", &[("mrUrl", FRONT_MR), ("otherMrs", BACK_MR)]);
        env.service.complete_step(&agent.id, input).await.expect("ship");
        settle().await;
        let followed: Vec<String> = env
            .agent(&agent.id)
            .merge_requests
            .into_iter()
            .map(|merge_request| merge_request.url)
            .collect();
        assert_eq!(followed, [FRONT_MR, BACK_MR]);

        let merged = || ForgeReading {
            state: MergeRequestState::Merged,
            ..reading()
        };
        env.forge.set(FRONT_MR, Ok(merged()));
        env.forge.set(
            BACK_MR,
            Ok(ForgeReading {
                pipeline: PipelineState::Running,
                ..reading()
            }),
        );
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        env.forge.set(BACK_MR, Ok(merged()));
        env.clock.advance_ms(31_000);
        env.service.poll_merge_requests().await.expect("poll");
        settle().await;
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
    }

    #[tokio::test]
    async fn warns_the_user_about_a_project_that_is_not_declared() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let message = refusal(env.service.request_repo(&agent.id, "billing", "ajouter un champ").await);
        assert!(message.starts_with("projet inconnu : billing. Projets déclarés : aucun."));
        assert!(
            env.last_message()
                .text
                .contains("a besoin d'un autre dépôt, billing, qui n'est pas un projet déclaré")
        );
        assert_eq!(
            env.card_of(MessageKind::RepoUndeclared).detail.as_deref(),
            Some("billing")
        );
    }

    #[tokio::test]
    async fn carries_the_second_folder_into_the_sessions_the_briefs_and_the_commit_check() {
        let env = Env::new();
        with_second_project(&env).await;
        let agent = env.launch_default().await;
        env.service
            .request_repo(&agent.id, "web", "adapter le formulaire")
            .await
            .expect("reply");
        let second = env.agent(&agent.id).workspaces.remove(0).worktree_path;
        assert!(
            env.service
                .next_step(&agent.id)
                .expect("brief")
                .contains(&format!("Working folder (project web): {second}"))
        );
        env.walk_to(&agent.id, "implementation").await;
        assert_eq!(env.terminals.last().arg("--add-dir"), Some(second.as_str()));

        std::fs::write(Path::new(&second).join("draft.txt"), "work").expect("draft");
        let message = refusal(
            env.service
                .complete_step(&agent.id, env.fields_for("implementation", &[]))
                .await,
        );
        assert!(message.starts_with(&format!("git status n'est pas propre dans {second} :")));
    }
}

mod work_on_a_merge_request_whose_branch_nobody_named {
    use super::*;

    async fn on_a_merge_request(env: &Env) -> AgentRecord {
        git(&env.repo, &["branch", "fix/mr-branch"]);
        let input = CreateAgentInput {
            steps: Some(planned(&["qualification", "implementation"])),
            start_at: Some("implementation".to_owned()),
            mr_url: Some("https://gitlab.example/mr/9".to_owned()),
            ..env.launch_input()
        };
        env.launch(input).await
    }

    #[tokio::test]
    async fn starts_without_a_branch_and_tells_the_agent_to_find_the_one_of_the_merge_request() {
        let env = Env::new();
        let agent = on_a_merge_request(&env).await;
        assert_eq!(agent.branch, "");
        assert!(
            env.service
                .next_step(&agent.id)
                .expect("brief")
                .contains(NO_BRANCH_NOTICE)
        );
        assert!(
            env.service
                .on_session_start(&agent.id)
                .expect("brief")
                .contains("without a branch for now (base main)")
        );
        assert_eq!(
            refusal(
                env.service
                    .complete_step(&agent.id, env.fields_for("implementation", &[]))
                    .await
            ),
            NO_BRANCH_NOTICE
        );
        assert!(refusal(env.service.request_repo(&agent.id, "web", "x").await).starts_with("projet inconnu"));
    }

    #[tokio::test]
    async fn moves_the_agent_onto_the_branch_it_found_in_a_fresh_session_there_and_drops_the_folder_it_left() {
        let env = Env::new();
        let agent = on_a_merge_request(&env).await;
        let first_session = env.terminals.last();
        let reply = env
            .service
            .work_on_branch(&agent.id, "fix/mr-branch", Some("develop"))
            .await
            .expect("reply");
        let moved = env.agent(&agent.id);
        assert!(reply.starts_with(&format!(
            "Atlas settles you in {}, on fix/mr-branch.",
            moved.worktree_path
        )));
        assert_eq!(
            (moved.branch.as_str(), moved.base_branch.as_str(), moved.owns_worktree),
            ("fix/mr-branch", "develop", true)
        );
        assert_ne!(moved.worktree_path, agent.worktree_path);
        assert!(!Path::new(&agent.worktree_path).exists());
        assert_eq!(
            env.last_message().text,
            "L'agent s'installe sur la branche fix/mr-branch, qu'il a trouvée lui-même."
        );

        settle().await;
        assert!(first_session.is_killed());
        let fresh = env.terminals.last();
        assert_eq!(
            (fresh.request.cwd.as_str(), fresh.arg("--resume")),
            (moved.worktree_path.as_str(), None)
        );
        assert_eq!(
            env.service
                .work_on_branch(&agent.id, "fix/mr-branch", None)
                .await
                .expect("again"),
            format!("You are already on fix/mr-branch, in {}.", moved.worktree_path)
        );
    }

    #[tokio::test]
    async fn refuses_a_branch_that_does_not_exist_and_leaves_the_agent_where_it_is() {
        let env = Env::new();
        let agent = on_a_merge_request(&env).await;
        let message = refusal(env.service.work_on_branch(&agent.id, "missing/branch", None).await);
        assert_eq!(
            message,
            "impossible de s'installer sur missing/branch : la branche missing/branch n'existe ni dans le dépôt ni sur origin. work_on_branch ne prend qu'une branche qui existe déjà."
        );
        assert_eq!(env.agent(&agent.id).worktree_path, agent.worktree_path);
        assert!(env.service.has_live_session(&agent.id));
    }
}

mod archiving {
    use super::*;

    #[tokio::test]
    async fn takes_the_agent_off_the_board_closes_its_session_and_frees_its_folder_for_another_agent() {
        let env = Env::new();
        let mut events = env.service.subscribe();
        let in_place = || CreateAgentInput {
            in_place: Some(true),
            ..env.launch_input()
        };
        let agent = env.launch(in_place()).await;
        env.service.archive(&agent.id).expect("archive");
        assert!(env.terminals.last().is_killed());
        assert!(env.agent(&agent.id).archived_at.is_some());
        assert!(env.service.views().expect("views").is_empty());
        let mut archived = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let Event::Archived(agent_id) = event {
                archived.push(agent_id);
            }
        }
        assert_eq!(archived, std::slice::from_ref(&agent.id));
        // The folder is free again, and the branch and the folder were left as they were.
        env.launch(in_place()).await;
        assert!(env.repo.exists());
    }
}

mod supervision_and_broadcasts {
    use super::*;

    #[tokio::test]
    async fn flags_an_agent_past_the_threshold_of_its_brick_once_waiting_time_excluded() {
        let env = Env::new();
        let mut wakeups = env.wakeups();
        let agent = env.launch_default().await;
        let threshold = i64::from(env.catalogue()["qualification"].threshold_minutes);
        env.service.ask_user(&agent.id, "Question").expect("ask");
        env.clock.advance_minutes(threshold + 5);
        env.service.on_user_prompt(&agent.id, Some("réponse")).expect("answer");
        env.clock.advance_minutes(threshold - 1);
        assert!(env.service.supervise().expect("supervise").is_empty());

        env.clock.advance_minutes(2);
        let anomaly = Anomaly::Threshold {
            agent_id: agent.id.clone(),
        };
        assert_eq!(
            env.service.supervise().expect("supervise"),
            std::slice::from_ref(&anomaly)
        );
        assert_eq!(wakeups.try_recv().ok(), Some(Wakeup::Anomaly(anomaly)));
        assert!(env.agent(&agent.id).threshold_alerted);
        assert!(env.service.supervise().expect("supervise").is_empty());
        // A new step starts with its own threshold.
        env.close_step(&agent.id).await;
        assert!(!env.agent(&agent.id).threshold_alerted);
    }

    #[tokio::test]
    async fn hands_a_broadcast_to_an_agent_at_its_next_tool_call() {
        let env = Env::new();
        let agent = env.launch_default().await;
        assert_eq!(env.service.on_post_tool_use(&agent.id).expect("tool"), None);
        env.clock.advance_minutes(1);
        assert_eq!(
            env.service.broadcast("Ne poussez rien avant midi.").expect("broadcast"),
            1
        );
        assert_eq!(
            env.service.on_post_tool_use(&agent.id).expect("tool").as_deref(),
            Some("Message of the user to all the agents: Ne poussez rien avant midi.")
        );
        assert_eq!(env.service.on_post_tool_use(&agent.id).expect("tool"), None);
    }
}

mod installing_the_dependencies_of_a_new_worktree {
    use super::*;

    async fn with_setup(env: &Env, command: &str) {
        let input = RepoInput {
            name: "shop".to_owned(),
            path: env.repo_path(),
            setup: Some(Some(command.to_owned())),
            ..RepoInput::default()
        };
        env.service.projects().add(input).await.expect("project");
    }

    fn building(env: &Env) -> CreateAgentInput {
        CreateAgentInput {
            steps: Some(planned(&["qualification", "implementation"])),
            start_at: Some("implementation".to_owned()),
            ..env.launch_input()
        }
    }

    #[tokio::test]
    async fn installs_in_the_worktree_atlas_creates_and_makes_the_building_step_wait_for_it() {
        let env = Env::new();
        // What git prints rather than `pwd`, which under Windows answers in the spelling of its shell.
        with_setup(&env, "sleep 0.4 && git rev-parse --show-toplevel").await;
        let agent = env.launch(building(&env)).await;
        // Asked at once, the brief says the install is still running.
        assert!(
            env.service
                .next_step(&agent.id)
                .expect("brief")
                .contains("Atlas is still installing the dependencies in")
        );
        let brief = env.service.next_step_when_ready(&agent.id, false).await.expect("brief");
        assert!(!brief.contains("dépendances"));
        let log = std::fs::read_to_string(env.home.join("agents").join(&agent.id).join("setup-1.log")).expect("log");
        assert_eq!(log.trim(), agent.worktree_path);
    }

    #[tokio::test]
    async fn forgets_an_install_in_a_folder_the_agent_left() {
        let env = Env::new();
        with_setup(&env, "sleep 5").await;
        let agent = env.launch(building(&env)).await;
        assert_eq!(env.service.setup_notices(&env.agent(&agent.id)).len(), 1);
        env.store
            .update_agent(
                &agent.id,
                AgentPatch {
                    worktree_path: Some("/elsewhere".to_owned()),
                    ..AgentPatch::default()
                },
            )
            .expect("moved");
        let moved = env.agent(&agent.id);
        assert!(env.service.setup_notices(&moved).is_empty());
        let started = std::time::Instant::now();
        env.service.next_step_when_ready(&agent.id, false).await.expect("brief");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn tells_the_building_step_and_the_user_when_the_install_failed() {
        let env = Env::new();
        with_setup(&env, "exit 3").await;
        let agent = env.launch(building(&env)).await;
        let brief = env.service.next_step_when_ready(&agent.id, false).await.expect("brief");
        assert!(brief.contains(&format!(
            "Installing the dependencies failed in {} (exit 3)",
            agent.worktree_path
        )));
        tick().await;
        assert!(
            env.last_message()
                .text
                .starts_with("L'installation des dépendances de PROJ-224 a échoué (exit 3) : voir ")
        );
        let detail = env.card_of(MessageKind::InstallFailed).detail.expect("detail");
        assert!(detail.starts_with("exit 3, voir "));
    }

    #[tokio::test]
    async fn leaves_a_folder_atlas_did_not_create_as_it_is() {
        let env = Env::new();
        with_setup(&env, "pwd").await;
        let agent = env
            .launch(CreateAgentInput {
                in_place: Some(true),
                ..building(&env)
            })
            .await;
        settle().await;
        assert!(!env.home.join("agents").join(&agent.id).join("setup-1.log").exists());
    }
}

mod the_memory_of_a_project {
    use super::*;

    #[tokio::test]
    async fn offers_a_note_to_the_user_who_decides_to_keep_it() {
        let env = Env::new();
        let agent = env.launch_default().await;
        assert_eq!(
            env.service
                .propose_note(&agent.id, "L'API tourne sur api.test", None, false)
                .expect("undeclared"),
            "This repository is not a project declared in Atlas: nothing to keep, go on with your work."
        );
        let input = RepoInput {
            name: "shop".to_owned(),
            path: env.repo_path(),
            ..RepoInput::default()
        };
        env.service.projects().add(input).await.expect("project");

        env.service
            .propose_note(&agent.id, " L'API tourne sur api.test ", None, false)
            .expect("proposed");
        let message = env.last_message();
        assert_eq!(
            message.text,
            "L'agent qui travaille sur PROJ-224 propose de retenir pour le projet shop : L'API tourne sur api.test"
        );
        assert_eq!(env.card_of(MessageKind::Note).ticket_ref.as_deref(), Some("PROJ-224"));
        let save = MessageAction::SaveNote {
            repo: Some("shop".to_owned()),
            note: "L'API tourne sur api.test".to_owned(),
        };
        assert_eq!(message.actions, [save]);
        // Nothing is kept until the user says so.
        assert!(
            env.service
                .projects()
                .require("shop")
                .expect("project")
                .notes
                .is_empty()
        );

        env.service
            .projects()
            .add_note("shop", "L'API tourne sur api.test")
            .expect("kept");
        assert_eq!(
            env.service
                .propose_note(&agent.id, "L'API tourne sur api.test", Some("shop"), false)
                .expect("known"),
            "This note is already in memory. Go on with your work."
        );
        env.service
            .propose_note(&agent.id, "Commits en anglais", None, true)
            .expect("for all");
        assert_eq!(
            env.last_message().actions,
            [MessageAction::SaveNote {
                repo: None,
                note: "Commits en anglais".to_owned()
            }]
        );
        assert_eq!(
            refusal(env.service.propose_note(&agent.id, "deux\nlignes", None, false)),
            "note refusée : une seule ligne, 300 caractères au plus"
        );
    }

    #[tokio::test]
    async fn changes_the_catalogue_only_once_the_user_validates_it() {
        let env = Env::new();
        let change = CatalogueChange::Disable {
            id: "rapport".to_owned(),
        };
        assert_eq!(
            refusal(env.service.propose_catalogue_change(change.clone(), " ")),
            "reason : texte vide"
        );
        env.service
            .propose_catalogue_change(change.clone(), "L'utilisateur ne fait plus de rapports.")
            .expect("proposed");
        let message = env.last_message();
        assert_eq!(
            message.text,
            "L'orchestrateur propose de désactiver la brique rapport. L'utilisateur ne fait plus de rapports."
        );
        assert_eq!(
            env.card_of(MessageKind::Catalogue).detail.as_deref(),
            Some("L'utilisateur ne fait plus de rapports.")
        );
        assert_eq!(
            message.actions,
            [MessageAction::ApplyCatalogueChange {
                change: change.clone(),
                decision: None
            }]
        );
        assert!(!env.service.catalogue()["rapport"].is_disabled);

        let decided = env
            .service
            .decide_catalogue_change(&message.id, CatalogueDecision::Applied)
            .expect("applied");
        assert!(env.service.catalogue()["rapport"].is_disabled);
        // The card shows the decision from then on, after a reload too.
        assert_eq!(
            decided.actions,
            [MessageAction::ApplyCatalogueChange {
                change,
                decision: Some(CatalogueDecision::Applied)
            }]
        );
        assert_eq!(env.last_message(), decided);
        assert_eq!(
            refusal(
                env.service
                    .decide_catalogue_change(&message.id, CatalogueDecision::Refused)
            ),
            "ce changement est déjà appliqué"
        );
    }

    #[tokio::test]
    async fn keeps_the_catalogue_as_it_is_when_the_user_refuses_a_change() {
        let env = Env::new();
        let change = CatalogueChange::Disable {
            id: "rapport".to_owned(),
        };
        env.service
            .propose_catalogue_change(change, "Plus de rapports.")
            .expect("proposed");
        let message = env.last_message();
        env.service
            .decide_catalogue_change(&message.id, CatalogueDecision::Refused)
            .expect("refused");
        assert!(!env.service.catalogue()["rapport"].is_disabled);
        assert_eq!(
            refusal(
                env.service
                    .decide_catalogue_change(&message.id, CatalogueDecision::Applied)
            ),
            "ce changement est déjà refusé"
        );
        assert_eq!(
            refusal(env.service.decide_catalogue_change("ghost", CatalogueDecision::Applied)),
            "message inconnu : ghost"
        );
    }
}

#[test]
fn shows_a_command_line_that_can_be_read_and_rerun() {
    assert_eq!(quote_argument("--model"), "--model");
    assert_eq!(quote_argument("/wt/proj-1"), "/wt/proj-1");
    assert_eq!(quote_argument("l'agent attend"), "'l'\\''agent attend'");
    assert_eq!(quote_argument(""), "''");
}

#[test]
fn reads_a_field_as_text_whatever_the_agent_handed() {
    let fields: HashMap<String, FieldValue> =
        serde_json::from_str(r#"{"a":" x ","b":2,"c":["u","v"],"d":[]}"#).expect("fields");
    assert_eq!(fields["a"], text(" x "));
    assert_eq!(field_text(fields.get("a")), "x");
    assert_eq!(field_text(fields.get("b")), "2");
    assert_eq!(field_text(fields.get("c")), "- u\n- v");
    assert_eq!(field_text(fields.get("d")), "none");
    assert_eq!(field_text(None), "");
}

mod grouping_agents_into_channels {
    use super::*;

    #[tokio::test]
    async fn launches_an_agent_into_a_channel_and_shows_it_there() {
        let env = Env::new();
        let channel = env
            .service
            .create_channel("  Relances clients ", false, None, Some(" PROJ-200 "))
            .expect("channel");
        assert_eq!(
            (channel.title.as_str(), channel.ticket_ref.as_deref()),
            ("Relances clients", Some("PROJ-200"))
        );
        let agent = env
            .launch(CreateAgentInput {
                channel_id: Some(channel.id.clone()),
                ..env.launch_input()
            })
            .await;
        let joined = |agent_channel: Option<crate::contract::ChannelRef>| agent_channel.map(|channel| channel.id);
        assert_eq!(joined(agent.channel), Some(channel.id.clone()));
        assert_eq!(
            joined(env.service.views().expect("views").remove(0).channel),
            Some(channel.id)
        );
    }

    #[tokio::test]
    async fn sends_each_agent_of_the_board_with_the_sums_of_its_workflow() {
        let env = Env::new();
        let agent = env
            .launch_with(&["qualification", "implementation", "review", "correction"])
            .await;
        let patch = crate::store::StepPatch {
            state: Some(StepState::Done),
            tool_calls: Some(Some(7)),
            ..crate::store::StepPatch::default()
        };
        for step in &agent.steps[..3] {
            env.store.update_step(&step.id, patch.clone()).expect("patch");
        }
        let summary = env.service.views().expect("views").remove(0).summary;
        // The review loops on its correction: only the catalogue in service says so.
        assert_eq!(
            (summary.done_step_count, summary.step_count, summary.loop_pass_count),
            (3, 4, 1)
        );
        assert_eq!(summary.tool_calls, Some(21));
    }

    #[tokio::test]
    async fn refuses_a_launch_into_an_unknown_channel_before_making_its_folder() {
        let env = Env::new();
        let refused = refusal(
            env.service
                .launch(CreateAgentInput {
                    channel_id: Some("channel-x".to_owned()),
                    ..env.launch_input()
                })
                .await,
        );
        assert!(refused.contains("channel-x"), "{refused}");
        assert!(env.store.list_agents(true).expect("agents").is_empty());
        assert_eq!(env.terminals.count(), 0);
    }

    #[tokio::test]
    async fn opens_a_channel_in_the_name_of_a_work_launched_on_its_own() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let channel = env.service.channel_views(false).expect("channels").remove(0);
        assert_eq!(agent.channel.expect("channel").id, channel.id);
        assert_eq!(channel.title, "Relances par e-mail");
        assert!(refusal(env.service.create_channel(" ", false, None, None)).contains("nom du channel"));
    }
}

mod following_merge_requests {
    use super::*;
    use crate::clock::iso;
    use crate::contract::{DeliveryRef, SettingInput, SettingScope};
    use crate::forge::{FailedJob, ForgeThread, ThreadNote};
    use crate::testing::{MR, thread};

    async fn launch_on_merge_request(env: &Env) -> AgentRecord {
        env.launch(CreateAgentInput {
            mr_url: Some(MR.to_owned()),
            steps: Some(planned(&["tache"])),
            ..env.launch_input()
        })
        .await
    }

    #[tokio::test]
    async fn reads_a_merge_request_and_tells_the_board_what_changed() {
        let env = Env::new();
        let agent = launch_on_merge_request(&env).await;
        env.forge.set(
            MR,
            Ok(ForgeReading {
                pipeline: PipelineState::Running,
                threads: vec![thread("d1", "n1")],
                ..reading()
            }),
        );
        let mut events = env.service.subscribe();
        env.service.poll_merge_requests().await.expect("poll");
        let merge_request = &env.agent(&agent.id).merge_requests[0];
        assert_eq!(
            (merge_request.title.as_deref(), merge_request.pipeline),
            (Some("feat: relances"), Some(PipelineState::Running))
        );
        assert_eq!(merge_request.pending_threads().count(), 1);
        assert!(matches!(events.try_recv(), Ok(Event::Agent(_))));
        assert!(matches!(events.try_recv(), Ok(Event::Deliveries)));
        assert!(matches!(events.try_recv(), Ok(Event::Channel(_))));

        // Read again before its time: nothing new is asked of the forge.
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(env.forge.reads(), 1);
        // A running pipeline is read again within the minute; the same answer is no news.
        env.clock.advance_ms(31_000);
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(env.forge.reads(), 2);
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn keeps_what_it_knew_when_the_forge_cannot_be_read() {
        let env = Env::new();
        let agent = launch_on_merge_request(&env).await;
        env.forge.set(MR, Ok(reading()));
        env.service.poll_merge_requests().await.expect("poll");
        env.forge.set(MR, Err("glab failed: 401 Unauthorized".to_owned()));
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
        let merge_request = &env.agent(&agent.id).merge_requests[0];
        assert_eq!(merge_request.pipeline, Some(PipelineState::Success));
        assert_eq!(
            merge_request.read_error.as_deref(),
            Some("glab failed: 401 Unauthorized")
        );
    }

    #[tokio::test]
    async fn stops_reading_a_merge_request_once_merged() {
        let env = Env::new();
        launch_on_merge_request(&env).await;
        env.forge.set(
            MR,
            Ok(ForgeReading {
                state: MergeRequestState::Merged,
                ..reading()
            }),
        );
        env.service.poll_merge_requests().await.expect("poll");
        env.clock.advance_minutes(60);
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(env.forge.reads(), 1);
    }

    #[tokio::test]
    async fn leaves_alone_a_link_of_a_forge_it_does_not_read() {
        let env = Env::new();
        env.launch(CreateAgentInput {
            mr_url: Some("https://forge.test/mr/4".to_owned()),
            steps: Some(planned(&["tache"])),
            ..env.launch_input()
        })
        .await;
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(env.forge.reads(), 0);
    }

    /// Walks an agent of the default workflow to its ship, which opens the merge request `MR`.
    async fn ship_the_merge_request(env: &Env) -> AgentRecord {
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "ship").await;
        let input = env.fields_for("ship", &[("mrUrl", MR)]);
        env.service.complete_step(&agent.id, input).await.expect("ship");
        settle().await;
        let delivered = env.agent(&agent.id);
        assert_eq!(delivered.status, AgentStatus::Done);
        delivered
    }

    /// Polls, moves the clock past the quiet while, and polls again.
    async fn poll_past_the_quiet(env: &Env) {
        env.service.poll_merge_requests().await.expect("poll");
        env.clock.advance_minutes(6);
        env.service.poll_merge_requests().await.expect("poll");
        settle().await;
    }

    const OTHER_MR: &str = "https://github.com/cairn/web/pull/3";

    /// Walks an agent to its ship, which opens one merge request in each of two repositories.
    async fn ship_two_merge_requests(env: &Env) -> AgentRecord {
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "ship").await;
        let input = env.fields_for("ship", &[("mrUrl", MR), ("otherMrs", OTHER_MR)]);
        env.service.complete_step(&agent.id, input).await.expect("ship");
        settle().await;
        env.agent(&agent.id)
    }

    #[tokio::test]
    async fn waits_for_every_pipeline_then_hands_over_the_failure_of_a_second_merge_request() {
        let env = Env::new();
        let agent = ship_two_merge_requests(&env).await;
        env.forge.set(MR, Ok(reading()));
        env.forge.set(
            OTHER_MR,
            Ok(ForgeReading {
                pipeline: PipelineState::Running,
                ..reading()
            }),
        );
        poll_past_the_quiet(&env).await;
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);

        env.forge.set(
            OTHER_MR,
            Ok(ForgeReading {
                pipeline: PipelineState::Failed,
                failed_jobs: vec![FailedJob {
                    name: "web-build".to_owned(),
                    url: None,
                }],
                ..reading()
            }),
        );
        env.clock.advance_ms(31_000);
        env.service.poll_merge_requests().await.expect("poll");
        settle().await;
        assert_eq!(env.agent(&agent.id).step_id, "address-threads");
        let brief = env.service.next_step(&agent.id).expect("brief");
        assert!(brief.contains(&format!("({OTHER_MR})")), "{brief}");
        assert!(brief.contains("- web-build"), "{brief}");
    }

    #[tokio::test]
    async fn hands_over_the_thread_of_a_second_merge_request_and_posts_the_answer_there() {
        let env = Env::new();
        let agent = ship_two_merge_requests(&env).await;
        env.forge.set(MR, Ok(reading()));
        env.forge.set(
            OTHER_MR,
            Ok(ForgeReading {
                threads: vec![thread("w1", "n1")],
                ..reading()
            }),
        );
        poll_past_the_quiet(&env).await;
        assert_eq!(env.agent(&agent.id).step_id, "address-threads");
        assert!(env.service.next_step(&agent.id).expect("brief").contains("thread `w1`"));
        assert!(refusal(env.service.complete_step(&agent.id, fix_fields(&env)).await).contains("w1"));
        env.service
            .reply_to_thread(&agent.id, "w1", Some("Corrigé."))
            .await
            .expect("reply");
        let answered = env.agent(&agent.id).merge_requests;
        assert!(answered[0].answers.is_empty() && answered[1].answers.contains_key("w1"));
        env.service
            .complete_step(&agent.id, fix_fields(&env))
            .await
            .expect("fix");
    }

    fn fix_fields(env: &Env) -> CompleteStepInput {
        env.fields_for("address-threads", &[])
    }

    #[tokio::test]
    async fn forces_the_feedback_step_past_an_unanswered_thread_and_ships() {
        let env = Env::new();
        let agent = ship_the_merge_request(&env).await;
        hand_over_a_thread(&env, "w1").await;
        assert_eq!(env.agent(&agent.id).step_id, "address-threads");
        let feedback_session = env.terminals.last();
        let sessions = env.terminals.count();

        env.service.skip_step(&agent.id).await.expect("skip");
        settle().await;

        assert!(feedback_session.is_killed());
        let forced = env.agent(&agent.id);
        assert_eq!(forced.step_id, "ship");
        assert_eq!(env.terminals.count(), sessions + 1);
        let step = forced
            .steps
            .iter()
            .find(|step| step.brick_id == "address-threads")
            .expect("feedback step");
        assert_eq!(step.state, StepState::Done);
        let output = step.output.as_ref().expect("output");
        for field in ["fixed", "declined", "checks"] {
            assert!(output[field].contains("forced by the user"), "{field}: {output:?}");
        }
        assert!(forced.merge_requests[0].answers["w1"].is_silent);
    }

    #[tokio::test]
    async fn does_not_hand_a_forced_thread_over_again_on_the_next_watch_pass() {
        let env = Env::new();
        let agent = ship_the_merge_request(&env).await;
        hand_over_a_thread(&env, "w1").await;
        env.service.skip_step(&agent.id).await.expect("skip");
        settle().await;
        env.service
            .complete_step(&agent.id, env.fields_for("ship", &[("mrUrl", MR)]))
            .await
            .expect("ship");
        settle().await;

        poll_past_the_quiet(&env).await;

        assert!(
            env.agent(&agent.id)
                .steps
                .iter()
                .filter(|step| step.brick_id == "address-threads")
                .count()
                == 1,
            "the forced thread was handed over again"
        );
    }

    #[tokio::test]
    async fn refuses_to_force_a_step_that_does_not_address_feedback() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let message = refusal(env.service.skip_step(&agent.id).await);
        assert!(
            message.contains("seule une étape de retours peut être forcée"),
            "{message}"
        );
        assert_eq!(env.agent(&agent.id).step_id, "qualification");
    }

    #[tokio::test]
    async fn refuses_to_force_the_step_of_a_delivered_agent() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.walk_to(&agent.id, "ship").await;
        env.close_step(&agent.id).await;
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        let message = refusal(env.service.skip_step(&agent.id).await);
        assert_eq!(message, "le travail est déjà livré");
    }

    #[tokio::test]
    async fn goes_back_to_a_delivered_merge_request_once_its_reviewers_are_done_writing() {
        let env = Env::new();
        let agent = ship_the_merge_request(&env).await;
        let sessions = env.terminals.count();
        let commented = |pipeline| ForgeReading {
            pipeline,
            threads: vec![ForgeThread {
                last_note_at: iso(env.service.now()),
                ..thread("d1", "n1")
            }],
            ..reading()
        };
        env.forge.set(MR, Ok(commented(PipelineState::Running)));
        env.service.poll_merge_requests().await.expect("poll");
        env.forge.set(MR, Ok(commented(PipelineState::Success)));
        env.clock.advance_ms(31_000);
        env.service.poll_merge_requests().await.expect("poll");
        // The comment is too fresh: another one may follow.
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        assert_eq!(env.terminals.count(), sessions);

        env.clock.advance_minutes(5);
        env.service.poll_merge_requests().await.expect("poll");
        settle().await;
        assert_eq!(
            env.path(&agent.id)[7..],
            ["mr-watch:done", "address-threads:current", "ship:upcoming"]
        );
        assert_eq!(env.terminals.count(), sessions + 1);
        let watch = &env.agent(&agent.id).steps[7];
        assert_eq!(watch.findings, Some(1));
        let brief = env.service.next_step(&agent.id).expect("brief");
        assert!(brief.contains("thread `d1`, src/lib.rs:12, by reviewer"), "{brief}");
        assert!(brief.contains("  > Remarque d1"), "{brief}");
    }

    #[tokio::test]
    async fn closes_a_fix_only_once_each_thread_has_its_answer_then_converges() {
        let env = Env::new();
        let agent = ship_the_merge_request(&env).await;
        env.forge.set(
            MR,
            Ok(ForgeReading {
                threads: vec![thread("d1", "n1")],
                ..reading()
            }),
        );
        poll_past_the_quiet(&env).await;

        assert_eq!(
            refusal(env.service.complete_step(&agent.id, fix_fields(&env)).await),
            "threads sans réponse : d1. Réponds à chacun avec reply_to_thread : ce qui est corrigé et dans quel commit, ou pourquoi tu le laisses."
        );
        assert_eq!(
            refusal(env.service.reply_to_thread(&agent.id, "ghost", Some("?")).await),
            "thread inconnu : ghost. Les ids des threads ouverts sont dans la section feedback du dossier."
        );
        env.service
            .reply_to_thread(&agent.id, "d1", Some("Renommé dans abc123."))
            .await
            .expect("reply");
        assert_eq!(
            env.forge.replies(),
            [(
                "d1".to_owned(),
                "Renommé dans abc123.".to_owned(),
                "answer-1".to_owned()
            )]
        );
        env.service
            .complete_step(&agent.id, fix_fields(&env))
            .await
            .expect("fix");
        settle().await;
        assert_eq!(env.agent(&agent.id).step_id, "ship");
        env.service
            .complete_step(&agent.id, env.fields_for("ship", &[("mrUrl", MR)]))
            .await
            .expect("ship again");
        settle().await;
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        assert_eq!(
            env.last_message().text,
            "La MR de PROJ-224 a ses retours traités et attend votre relecture."
        );
        let steps = env.path(&agent.id).len();

        // The thread is still open, its last comment is the agent's answer: it waits for nobody.
        env.forge.set(
            MR,
            Ok(ForgeReading {
                threads: vec![thread("d1", "answer-1")],
                ..reading()
            }),
        );
        env.clock.advance_ms(31_000);
        poll_past_the_quiet(&env).await;
        let delivered = env.agent(&agent.id);
        assert_eq!(delivered.status, AgentStatus::Done);
        assert_eq!(delivered.steps.len(), steps);
        assert_eq!(delivered.merge_requests[0].pending_threads().count(), 0);
        assert_eq!(env.card_of(MessageKind::Delivered).detail, None);
    }

    #[tokio::test]
    async fn leaves_a_thread_that_waits_for_no_answer_out_of_the_feedback_and_of_the_board() {
        let env = Env::new();
        let agent = ship_the_merge_request(&env).await;
        let note = |id: &str, is_viewer| ThreadNote {
            id: id.to_owned(),
            is_viewer,
            is_bot: false,
            is_before_push: false,
        };
        let answered_outside = ForgeThread {
            notes: vec![note("n1", false), note("n2", true)],
            ..thread("done", "n2")
        };
        env.forge.set(
            MR,
            Ok(ForgeReading {
                threads: vec![thread("d1", "n3"), answered_outside],
                ..reading()
            }),
        );
        poll_past_the_quiet(&env).await;
        let watch = &env.agent(&agent.id).steps[7];
        assert_eq!(watch.findings, Some(1));
        let brief = env.service.next_step(&agent.id).expect("brief");
        assert!(
            brief.contains("thread `d1`") && !brief.contains("thread `done`"),
            "{brief}"
        );
        assert_eq!(
            env.service.views().expect("views")[0].merge_requests[0].pending_threads,
            1
        );
    }

    #[tokio::test]
    async fn closes_a_thread_without_a_word_until_someone_writes_in_it_again() {
        let env = Env::new();
        let agent = ship_the_merge_request(&env).await;
        let waiting = |last_note_id: &str| ForgeReading {
            threads: vec![thread("d1", last_note_id)],
            ..reading()
        };
        env.forge.set(MR, Ok(waiting("n1")));
        poll_past_the_quiet(&env).await;
        env.service
            .reply_to_thread(&agent.id, "d1", None)
            .await
            .expect("silent answer");
        assert!(env.forge.replies().is_empty());
        let merge_request = env.agent(&agent.id).merge_requests.remove(0);
        let answer = &merge_request.answers["d1"];
        assert_eq!((answer.note_id.as_str(), answer.is_silent), ("n1", true));
        assert_eq!(merge_request.pending_threads().count(), 0);
        env.service
            .complete_step(&agent.id, fix_fields(&env))
            .await
            .expect("fix");

        env.forge.set(MR, Ok(waiting("n2")));
        env.clock.advance_ms(301_000);
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(env.agent(&agent.id).merge_requests[0].pending_threads().count(), 1);
    }

    #[tokio::test]
    async fn hands_over_a_failed_pipeline_at_once_and_counts_a_thread_answered_again() {
        let env = Env::new();
        let agent = ship_the_merge_request(&env).await;
        env.forge.set(
            MR,
            Ok(ForgeReading {
                pipeline: PipelineState::Failed,
                failed_jobs: vec![FailedJob {
                    name: "lint".to_owned(),
                    url: Some("https://gitlab.com/j/1".to_owned()),
                }],
                ..reading()
            }),
        );
        env.service.poll_merge_requests().await.expect("poll");
        settle().await;
        let fixing = env.agent(&agent.id);
        assert_eq!(
            (fixing.step_id.as_str(), fixing.steps[7].findings),
            ("address-threads", Some(1))
        );
        let brief = env.service.next_step(&agent.id).expect("brief");
        assert!(brief.contains("- lint: https://gitlab.com/j/1"), "{brief}");
    }

    /// The watch reads one thread nobody saw before, once the quiet while is over.
    async fn hand_over_a_thread(env: &Env, thread_id: &str) {
        env.forge.set(
            MR,
            Ok(ForgeReading {
                threads: vec![thread(thread_id, "n1")],
                ..reading()
            }),
        );
        env.clock.advance_ms(31_000);
        poll_past_the_quiet(env).await;
    }

    /// Answers the thread, closes the fix with what it says it did, and ships it.
    async fn fix_and_ship(env: &Env, agent_id: &str, thread_id: &str) {
        env.service
            .reply_to_thread(agent_id, thread_id, Some("ok"))
            .await
            .expect("reply");
        let (fixed, declined) = (format!("fix of {thread_id}"), format!("nothing of {thread_id}"));
        let input = env.fields_for("address-threads", &[("fixed", &fixed), ("declined", &declined)]);
        env.service.complete_step(agent_id, input).await.expect("fix");
        settle().await;
        env.service
            .complete_step(agent_id, env.fields_for("ship", &[("mrUrl", MR)]))
            .await
            .expect("ship");
        settle().await;
    }

    /// What the latest watch pass handed over.
    fn latest_feedback(env: &Env, agent_id: &str) -> String {
        let agent = env.agent(agent_id);
        let passes = agent.steps.iter().rev();
        passes
            .filter_map(|step| step.output.as_ref()?.get("feedback"))
            .next()
            .expect("feedback")
            .clone()
    }

    #[tokio::test]
    async fn flags_a_file_only_when_the_pass_right_before_hit_it() {
        let env = Env::new();
        let agent = ship_the_merge_request(&env).await;
        let heading = "Files hit by two passes in a row:";
        let hits = [("d1", "src/lib.rs"), ("d2", "src/other.rs"), ("d3", "src/lib.rs")];
        for (id, path) in hits {
            env.forge.set(
                MR,
                Ok(ForgeReading {
                    threads: vec![ForgeThread {
                        path: Some(path.to_owned()),
                        ..thread(id, "n1")
                    }],
                    ..reading()
                }),
            );
            env.clock.advance_ms(31_000);
            poll_past_the_quiet(&env).await;
            let feedback = latest_feedback(&env, &agent.id);
            assert!(!feedback.contains(heading), "{feedback}");
            fix_and_ship(&env, &agent.id, id).await;
        }
        hand_over_a_thread(&env, "d4").await;
        let feedback = latest_feedback(&env, &agent.id);
        assert!(
            feedback.contains(&format!("{heading}\n- src/lib.rs: thread `d4`")),
            "{feedback}"
        );
        // The brief of the fix hands the section over.
        let brief = env.service.next_step(&agent.id).expect("brief");
        assert!(brief.contains(heading), "{brief}");
    }

    /// Has a shipped agent handle as many rounds as Atlas starts by itself, then a thread more arrives.
    async fn run_out_of_passes(env: &Env) -> AgentRecord {
        let agent = ship_the_merge_request(env).await;
        let max_passes = env.catalogue()["mr-watch"].max_passes.expect("max passes");
        for pass in 1..=max_passes {
            hand_over_a_thread(env, &format!("d{pass}")).await;
            fix_and_ship(env, &agent.id, &format!("d{pass}")).await;
        }
        hand_over_a_thread(env, "last").await;
        env.agent(&agent.id)
    }

    #[tokio::test]
    async fn leaves_the_feedback_to_the_user_once_after_its_last_pass() {
        let env = Env::new();
        let left = run_out_of_passes(&env).await;
        assert_eq!(left.status, AgentStatus::Done);
        let reason = "5 séries de retours déjà traitées sur la MR, et il en reste";
        assert_eq!(
            env.last_message().text,
            format!("PROJ-224 : {reason}. Que voulez-vous faire ?")
        );
        let detail = env.card_of(MessageKind::Hold).detail.expect("hand-over");
        assert!(detail.starts_with(reason), "{detail}");
        let pending = format!("- src/lib.rs:12, par reviewer : {}", thread("last", "n1").url);
        assert!(detail.contains(&pending), "{detail}");
        for pass in 1..=5 {
            let attempt = format!("Passe {pass}\nCorrigé : fix of d{pass}\nDécliné : nothing of d{pass}");
            assert!(detail.contains(&attempt), "{detail}");
        }
        assert!(!detail.contains("Jobs en échec"), "{detail}");

        // The same thread is not told twice.
        let told = env.last_message().id;
        poll_past_the_quiet(&env).await;
        assert_eq!(env.last_message().id, told);
    }

    #[tokio::test]
    async fn translates_an_empty_attempt_in_the_hand_over() {
        let env = Env::new();
        let agent = ship_the_merge_request(&env).await;
        let max_passes = env.catalogue()["mr-watch"].max_passes.expect("max passes");
        for pass in 1..=max_passes {
            let id = format!("d{pass}");
            hand_over_a_thread(&env, &id).await;
            env.service
                .reply_to_thread(&agent.id, &id, Some("ok"))
                .await
                .expect("reply");
            let input = env.fields_for("address-threads", &[("declined", "none")]);
            env.service.complete_step(&agent.id, input).await.expect("fix");
            settle().await;
            env.service
                .complete_step(&agent.id, env.fields_for("ship", &[("mrUrl", MR)]))
                .await
                .expect("ship");
            settle().await;
        }
        hand_over_a_thread(&env, "last").await;
        let detail = env.card_of(MessageKind::Hold).detail.expect("hand-over");
        assert!(detail.contains("Décliné : aucun"), "{detail}");
    }

    #[tokio::test]
    async fn names_the_failed_jobs_it_leaves_to_the_user_after_its_last_pass() {
        let env = Env::new();
        let agent = ship_the_merge_request(&env).await;
        let max_passes = env.catalogue()["mr-watch"].max_passes.expect("max passes");
        for pass in 1..=max_passes + 1 {
            // Each fix is a commit, whose pipeline fails again.
            env.forge.set(
                MR,
                Ok(ForgeReading {
                    pipeline: PipelineState::Failed,
                    head_sha: format!("commit-{pass}"),
                    failed_jobs: vec![FailedJob {
                        name: "lint".to_owned(),
                        url: Some("https://gitlab.com/j/1".to_owned()),
                    }],
                    ..reading()
                }),
            );
            env.clock.advance_minutes(6);
            env.service.poll_merge_requests().await.expect("poll");
            settle().await;
            if pass <= max_passes {
                env.service
                    .complete_step(&agent.id, fix_fields(&env))
                    .await
                    .expect("fix");
                settle().await;
                env.service
                    .complete_step(&agent.id, env.fields_for("ship", &[("mrUrl", MR)]))
                    .await
                    .expect("ship");
                settle().await;
                // The pipeline of the commit already handed over: nothing starts again on it.
                env.clock.advance_minutes(6);
                env.service.poll_merge_requests().await.expect("poll");
            }
            assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        }
        let detail = env.card_of(MessageKind::Hold).detail.expect("hand-over");
        assert!(
            detail.contains("Jobs en échec :\n- lint : https://gitlab.com/j/1"),
            "{detail}"
        );
        assert!(!detail.contains("Threads en attente"), "{detail}");
    }

    #[tokio::test]
    async fn leaves_the_feedback_to_the_user_in_his_language() {
        let env = Env::new();
        env.service
            .set_language(crate::language::Language::En)
            .expect("language");
        let agent = ship_the_merge_request(&env).await;
        let max_passes = env.catalogue()["mr-watch"].max_passes.expect("max passes");
        for pass in 1..=max_passes {
            hand_over_a_thread(&env, &format!("d{pass}")).await;
            fix_and_ship(&env, &agent.id, &format!("d{pass}")).await;
        }
        env.forge.set(
            MR,
            Ok(ForgeReading {
                threads: vec![ForgeThread {
                    path: None,
                    line: None,
                    ..thread("general", "n1")
                }],
                ..reading()
            }),
        );
        poll_past_the_quiet(&env).await;

        let detail = env.card_of(MessageKind::Hold).detail.expect("hand-over");
        for expected in [
            "5 rounds of feedback already handled on the MR, and some is left".to_owned(),
            format!(
                "Pending threads:\n- general, by reviewer: {}",
                thread("general", "n1").url
            ),
            "Attempts:\nPass 1\nFixed: fix of d1\nDeclined: ".to_owned(),
            "Handling the feedback, under Deliveries, grants one more pass.".to_owned(),
        ] {
            assert!(detail.contains(&expected), "{expected}: {detail}");
        }
    }

    #[tokio::test]
    async fn handles_the_feedback_after_the_cap_when_the_user_asks_from_the_deliveries() {
        let env = Env::new();
        let agent = run_out_of_passes(&env).await;
        let delivery = DeliveryRef {
            agent_id: agent.id.clone(),
            url: MR.to_owned(),
            head_sha: None,
        };
        let has_feedback = || env.service.delivery_views().expect("views")[0].has_feedback;
        assert!(has_feedback());
        env.service.address_delivery(&delivery).await.expect("address");
        settle().await;
        let resumed = env.agent(&agent.id);
        assert_eq!(
            (resumed.status, resumed.step_id.as_str()),
            (AgentStatus::Working, "address-threads")
        );
        assert!(!has_feedback());
        assert!(refusal(env.service.address_delivery(&delivery).await).contains("travaille encore"));
        fix_and_ship(&env, &agent.id, "last").await;
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        env.forge.set(MR, Ok(reading()));
        assert!(refusal(env.service.address_delivery(&delivery).await).contains("plus de retour"));
    }

    #[tokio::test]
    async fn leaves_the_feedback_alone_when_the_user_said_so_and_says_nothing_was_handled() {
        let env = Env::new();
        let agent = ship_the_merge_request(&env).await;
        let set = |value: &str| {
            let input = SettingInput {
                key: atlas_link::settings::FEEDBACK.to_owned(),
                value: Some(value.to_owned()),
                scope: SettingScope::Everywhere,
            };
            env.service.set_setting(&input).expect("setting");
        };
        set(atlas_link::settings::OFF);
        hand_over_a_thread(&env, "d1").await;
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        assert!(env.service.delivery_views().expect("views")[0].has_feedback);
        // Allowed again, what waited is news.
        set(atlas_link::settings::ON);
        env.service.poll_merge_requests().await.expect("poll");
        settle().await;
        assert_eq!(env.agent(&agent.id).step_id, "address-threads");
    }

    #[tokio::test]
    async fn leaves_the_feedback_alone_once_the_user_disabled_the_brick() {
        let env = Env::new();
        let disable = CatalogueChange::Disable {
            id: "mr-watch".to_owned(),
        };
        crate::catalogue::apply_change(&env.home, &env.catalogue(), &env.config.default_steps, &disable)
            .expect("disable");
        let agent = ship_the_merge_request(&env).await;
        hand_over_a_thread(&env, "d1").await;
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        assert!(!env.path(&agent.id).iter().any(|step| step.starts_with("mr-watch")));
    }

    /// An agent launched on a merge request that exists, to handle its feedback.
    async fn launch_on_feedback(env: &Env) -> AgentRecord {
        env.launch(CreateAgentInput {
            mr_url: Some(MR.to_owned()),
            steps: Some(planned(&["mr-watch", "address-threads", "ship"])),
            ..env.launch_input()
        })
        .await
    }

    #[tokio::test]
    async fn hands_a_merge_request_it_could_never_read_to_the_user_once() {
        let env = Env::new();
        let agent = launch_on_feedback(&env).await;
        env.forge.set(MR, Err("401 Unauthorized".to_owned()));
        env.service.poll_merge_requests().await.expect("poll");
        let waiting = env.agent(&agent.id);
        let reason = "lecture de la MR impossible : 401 Unauthorized";
        assert_eq!(
            (waiting.status, waiting.status_reason.as_deref()),
            (AgentStatus::Working, Some(reason))
        );
        env.clock.advance_minutes(11);
        env.service.poll_merge_requests().await.expect("poll");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Blocked);
        assert_eq!(env.card_of(MessageKind::Hold).detail.as_deref(), Some(reason));
        // Resumed by the user, it reads again.
        env.service.resume(&agent.id, None).expect("resume");
        hand_over_a_thread(&env, "d1").await;
        assert_eq!(env.agent(&agent.id).step_id, "address-threads");
    }

    #[tokio::test]
    async fn never_waits_for_a_pipeline_and_ends_without_any_feedback() {
        let env = Env::new();
        let agent = launch_on_feedback(&env).await;
        env.service.recover_after_restart().expect("recover");
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
        env.forge.set(
            MR,
            Ok(ForgeReading {
                pipeline: PipelineState::Running,
                ..reading()
            }),
        );
        env.service.poll_merge_requests().await.expect("poll");
        settle().await;
        let ended = env.agent(&agent.id);
        assert_eq!((ended.status, ended.steps[0].findings), (AgentStatus::Done, Some(0)));
        assert!(latest_feedback(&env, &agent.id).contains("Pipeline still running."));
    }
}
