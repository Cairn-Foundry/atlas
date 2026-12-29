// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The channels, their cards, the settings, the sensitive actions and the launches that wait.

use atlas_link::settings::{ADVISED, ALLOW_MERGE, OFF, ON, QUIET_DAYS, RESUME, SESSIONS, TONE_STYLE};
use serde_json::{Value, json};

use super::*;
use crate::contract::{
    AgentStatus, CardAnswerInput, CardContent, CardKind, CardOption, CardState, CardView, ChannelKind, ChannelState,
    CreateAgentInput, MergeRequestState, MessageAction, OnboardingStep, RepoInput, SettingInput, SettingScope,
};
use crate::forge::ForgeReading;
use crate::sensitive::Sensitive;
use crate::testing::{Env, planned, reading, refusal, settle};

const MR: &str = "https://gitlab.com/team/shop/-/merge_requests/7";
const DAY_MINUTES: i64 = 24 * 60;

fn open_card(env: &Env, kind: CardKind) -> CardView {
    let cards = env.store.open_cards().expect("cards");
    cards
        .into_iter()
        .find(|card| card.kind == kind)
        .unwrap_or_else(|| panic!("no open {} card", kind.as_str()))
}

fn state_of(env: &Env, channel_id: &str) -> ChannelState {
    let channel = env.store.require_channel(channel_id).expect("channel");
    env.service.channel_view(&channel).expect("view").state
}

fn everywhere(key: &str, value: &str) -> SettingInput {
    SettingInput {
        key: key.to_owned(),
        value: Some(value.to_owned()),
        scope: SettingScope::Everywhere,
    }
}

fn reply(text: &str) -> CardAnswerInput {
    CardAnswerInput::Reply { text: text.to_owned() }
}

fn merged(state: MergeRequestState) -> std::result::Result<ForgeReading, String> {
    Ok(ForgeReading { state, ..reading() })
}

mod cards {
    use super::*;

    #[tokio::test]
    async fn hands_the_answer_to_a_question_to_its_agent() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let channel_id = agent.channel.clone().expect("channel").id;
        let question = CardContent {
            title: "Quel délai ?".to_owned(),
            options: vec![CardOption {
                label: "7 jours".to_owned(),
                is_advised: true,
                ..CardOption::default()
            }],
            ..CardContent::default()
        };
        env.service.ask_user(&agent.id, question).expect("ask");
        assert_eq!(state_of(&env, &channel_id), ChannelState::Question);
        let card = open_card(&env, CardKind::Question);
        assert_eq!(card.channel_id.as_deref(), Some(channel_id.as_str()));

        let passed = env
            .service
            .answer_card(&card.id, reply("7 jours"))
            .await
            .expect("answer");
        assert_eq!(passed, None, "the agent has it: no session is woken");
        settle().await;
        assert!(env.terminals.last().written().contains("7 jours"));
        let settled = env.store.require_card(&card.id).expect("card");
        assert_eq!(
            (settled.state, settled.answer.as_deref()),
            (CardState::Answered, Some("7 jours"))
        );
        let decisions = env.store.list_decisions(&channel_id).expect("decisions");
        assert_eq!(decisions[0].choice, "7 jours");
        assert!(refusal(env.service.answer_card(&card.id, reply("encore")).await).contains("n'attend plus"));
    }

    #[tokio::test]
    async fn brings_the_card_of_a_plan_up_to_date_and_approves_the_version_it_shows() {
        let env = Env::new();
        let agent = env.launch_with(&["qualification", "plan", "implementation"]).await;
        env.walk_to(&agent.id, "plan").await;
        let submit = async |approach: &str| {
            env.service
                .complete_step(&agent.id, env.fields_for("plan", &[("plan", approach)]))
                .await
                .expect("submit");
        };
        submit("Première approche").await;
        let first = open_card(&env, CardKind::Plan);
        env.service
            .answer_card(&first.id, reply("Plus simple"))
            .await
            .expect("changes");
        assert_eq!(env.agent(&agent.id).step_id, "plan");
        submit("Seconde approche").await;
        let second = open_card(&env, CardKind::Plan);
        assert_eq!(second.content.version, Some(2));
        assert!(
            second
                .content
                .sections
                .iter()
                .any(|section| section.text == "Seconde approche")
        );
        env.service
            .answer_card(&second.id, CardAnswerInput::Approve)
            .await
            .expect("approve");
        settle().await;
        assert_eq!(env.agent(&agent.id).step_id, "implementation");
        assert!(env.store.open_cards().expect("cards").is_empty());
    }

    #[tokio::test]
    async fn closes_a_question_its_agent_no_longer_waits_on() {
        let env = Env::new();
        let agent = env.launch_default().await;
        env.service.ask_user(&agent.id, "Quel délai ?").expect("ask");
        let card = open_card(&env, CardKind::Question);
        // The master answered in the session itself.
        env.service.send_to_agent(&agent.id, "7 jours").expect("answer");
        assert_eq!(env.store.require_card(&card.id).expect("card").state, CardState::Closed);
    }

    #[tokio::test]
    async fn records_a_routine_choice_the_master_can_correct() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let channel_id = agent.channel.clone().expect("channel").id;
        env.service
            .record_decision(&agent.id, "Nom de la table", "payments", None)
            .expect("record");
        let decision = env.store.list_decisions(&channel_id).expect("decisions").remove(0);
        env.service
            .correct_decision(&decision.id, "payment_plans")
            .expect("correct");
        settle().await;
        assert!(env.terminals.last().written().contains("payment_plans"));

        env.service.set_setting(&everywhere(ADVISED, OFF)).expect("setting");
        let refused = refusal(env.service.record_decision(&agent.id, "a", "b", None));
        assert!(refused.contains("ask_user"), "{refused}");
    }
}

mod settings {
    use super::*;

    async fn env_with_project() -> Env {
        let env = Env::new();
        env.service
            .projects()
            .add(RepoInput {
                name: "shop".to_owned(),
                path: env.repo_path(),
                ..RepoInput::default()
            })
            .await
            .expect("project");
        env
    }

    #[tokio::test]
    async fn lets_the_most_precise_scope_win() {
        let env = env_with_project().await;
        let channel = env
            .service
            .create_channel("Panier", false, Some("shop"), None)
            .expect("channel");
        let set = |value: &str, scope: SettingScope| {
            let input = SettingInput {
                scope,
                ..everywhere(TONE_STYLE, value)
            };
            env.service.set_setting(&input).expect("setting");
        };
        let value = || env.service.setting(TONE_STYLE, Some(&channel)).expect("value");
        assert_eq!(value(), "direct");
        set("warm", SettingScope::Everywhere);
        assert_eq!(value(), "warm");
        set(
            "detailed",
            SettingScope::Project {
                name: "shop".to_owned(),
            },
        );
        assert_eq!(value(), "detailed");
        let id = channel.id.clone();
        set("direct", SettingScope::Channel { id });
        assert_eq!(value(), "direct");
        assert_eq!(env.service.setting(settings::TONE_STYLE, None).expect("value"), "warm");
    }

    #[tokio::test]
    async fn applies_what_widens_nothing_at_once_and_undoes_it() {
        let env = Env::new();
        env.service
            .ask_setting(everywhere(TONE_STYLE, "warm"), None)
            .expect("ask");
        assert_eq!(env.service.setting(settings::TONE_STYLE, None).expect("value"), "warm");
        let notice = env.last_message();
        let target = env.service.undo_target(&notice.id).expect("target");
        env.service.undo(&notice.id, &target).expect("undo");
        assert_eq!(
            env.service.setting(settings::TONE_STYLE, None).expect("value"),
            "direct"
        );
        assert!(refusal(env.service.undo_target(&notice.id)).contains("plus rien"));
    }

    #[tokio::test]
    async fn waits_for_a_click_before_it_lets_atlas_do_more() {
        let env = Env::new();
        for (key, value, before) in [(ALLOW_MERGE, "allow", "ask"), (SESSIONS, "5", "3")] {
            env.service.ask_setting(everywhere(key, value), None).expect("ask");
            assert_eq!(env.service.setting(key, None).expect("value"), before, "{key}");
            let card = open_card(&env, CardKind::Setting);
            env.service
                .answer_card(&card.id, CardAnswerInput::Approve)
                .await
                .expect("approve");
            assert_eq!(env.service.setting(key, None).expect("value"), value, "{key}");
        }
        // Going back to asking needs no click.
        env.service
            .ask_setting(everywhere(ALLOW_MERGE, "ask"), None)
            .expect("narrow");
        assert_eq!(env.service.setting(settings::ALLOW_MERGE, None).expect("value"), "ask");
    }

    #[tokio::test]
    async fn refuses_a_value_out_of_bounds_and_an_unknown_setting() {
        let env = Env::new();
        assert!(refusal(env.service.set_setting(&everywhere(SESSIONS, "11"))).contains("de 1 à 10"));
        assert!(refusal(env.service.set_setting(&everywhere("tone.volume", "1"))).contains("tone.volume"));
    }
}

mod permissions {
    use super::*;

    #[tokio::test]
    async fn holds_only_the_agent_that_asks_and_lets_it_go_on_once_allowed() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let (service, requester) = (env.service.clone(), Requester::Agent(agent.id.clone()));
        let asked = tokio::spawn(async move {
            service
                .ask_permission(requester, Sensitive::Merge, "gh pr merge 7")
                .await
        });
        settle().await;
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Waiting);
        let card = open_card(&env, CardKind::Confirmation);
        env.service
            .answer_card(&card.id, CardAnswerInput::Approve)
            .await
            .expect("allow");
        assert_eq!(asked.await.expect("join").expect("permission"), Permission::Allowed);
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Working);
    }

    #[tokio::test]
    async fn never_asks_again_once_the_master_said_always() {
        let env = Env::new();
        let ask = || {
            let service = env.service.clone();
            async move {
                service
                    .ask_permission(Requester::Thread(None), Sensitive::Install, "brew install jq")
                    .await
                    .expect("permission")
            }
        };
        let asked = tokio::spawn(ask());
        settle().await;
        let card = open_card(&env, CardKind::Confirmation);
        env.service
            .answer_card(&card.id, CardAnswerInput::ApproveAlways)
            .await
            .expect("always");
        assert_eq!(asked.await.expect("join"), Permission::Allowed);
        assert_eq!(ask().await, Permission::Allowed);
        assert!(env.store.open_cards().expect("cards").is_empty());
    }

    #[tokio::test]
    async fn closes_the_card_of_a_session_that_stopped_waiting() {
        let env = Env::new();
        let service = env.service.clone();
        let asked = tokio::spawn(async move {
            service
                .ask_permission(Requester::Thread(None), Sensitive::Delete, "rm -rf ~/x")
                .await
        });
        settle().await;
        let card = open_card(&env, CardKind::Confirmation);
        asked.abort();
        let _ = asked.await;
        assert_eq!(env.store.require_card(&card.id).expect("card").state, CardState::Closed);
    }
}

mod archiving {
    use super::*;

    #[tokio::test]
    async fn puts_away_a_quiet_channel_and_says_so_with_an_undo() {
        let env = Env::new();
        let channel = env.service.create_channel("Idée", false, None, None).expect("channel");
        env.clock.advance_minutes(6 * DAY_MINUTES);
        env.service.sweep_channels().expect("early");
        assert_eq!(env.service.archived_channel_count().expect("count"), 0);
        env.clock.advance_minutes(DAY_MINUTES + 1);
        env.service.sweep_channels().expect("late");
        assert_eq!(env.service.archived_channel_count().expect("count"), 1);
        let notice = env.last_message();
        assert!(matches!(
            notice.actions.as_slice(),
            [MessageAction::Undo { is_undone: false, .. }]
        ));
        let target = env.service.undo_target(&notice.id).expect("target");
        env.service.undo(&notice.id, &target).expect("undo");
        assert!(
            env.store
                .require_channel(&channel.id)
                .expect("channel")
                .archived_at
                .is_none()
        );
        // The undo is an activity of its own: the next sweep leaves the channel where it is.
        env.service.sweep_channels().expect("again");
        assert_eq!(env.service.archived_channel_count().expect("count"), 0);
    }

    #[tokio::test]
    async fn asks_before_it_puts_away_code_that_is_not_merged() {
        let env = Env::new();
        env.service.set_setting(&everywhere(QUIET_DAYS, "1")).expect("setting");
        let agent = env
            .launch_with(&["qualification", "implementation", "review", "ship"])
            .await;
        env.walk_to(&agent.id, "ship").await;
        env.close_step(&agent.id).await;
        assert_eq!(env.agent(&agent.id).status, AgentStatus::Done);
        env.clock.advance_minutes(2 * DAY_MINUTES);
        env.service.sweep_channels().expect("sweep");
        assert_eq!(env.service.archived_channel_count().expect("count"), 0);
        assert!(open_card(&env, CardKind::Question).agent_id.is_none());

        let channel_id = agent.channel.expect("channel").id;
        assert!(refusal(env.service.delete_channel(&channel_id)).contains("pas mergé"));
    }

    #[tokio::test]
    async fn refuses_to_put_away_a_channel_whose_agent_works() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let channel_id = agent.channel.expect("channel").id;
        assert!(refusal(env.service.archive_channel(&channel_id)).contains("travaille"));
        assert!(refusal(env.service.delete_channel(&channel_id)).contains("n'a pas fini"));
    }

    #[tokio::test]
    async fn keeps_a_name_the_master_chose() {
        let env = Env::new();
        let channel = env.service.create_channel("Idée", false, None, None).expect("channel");
        let title = || env.store.require_channel(&channel.id).expect("channel").title;
        env.service
            .describe_channel(&channel.id, Some("Panier"), None, None)
            .expect("describe");
        assert_eq!(title(), "Panier");
        env.service.rename_channel(&channel.id, "Mon panier").expect("rename");
        env.service
            .describe_channel(&channel.id, Some("Commande"), None, None)
            .expect("describe");
        assert_eq!(title(), "Mon panier");
    }

    #[tokio::test]
    async fn gives_each_project_one_permanent_channel() {
        let env = Env::new();
        let projects = env.service.projects();
        let shop = RepoInput {
            name: "shop".to_owned(),
            path: env.repo_path(),
            ..RepoInput::default()
        };
        projects.add(shop).await.expect("project");
        env.service.ensure_upkeep_channels().expect("first");
        env.service.ensure_upkeep_channels().expect("second");
        let channel = env.service.channel_views(false).expect("channels");
        assert_eq!(channel.len(), 1);
        assert_eq!(channel[0].kind, ChannelKind::Upkeep);
        assert!(refusal(env.service.archive_channel(&channel[0].id)).contains("permanent"));
        projects.remove("shop").expect("remove");
        env.service.ensure_upkeep_channels().expect("third");
        assert!(env.service.channel_views(false).expect("channels").is_empty());
    }
}

mod launches {
    use super::*;

    fn input(env: &Env, title: &str) -> Value {
        json!({
            "title": title, "repoPath": env.repo_path(),
            "steps": ["tache"], "reason": "Demandé.",
        })
    }

    fn after_merge() -> ConditionInput {
        ConditionInput {
            mr_url: Some(MR.to_owned()),
            ..ConditionInput::default()
        }
    }

    fn agent_count(env: &Env) -> usize {
        env.store.list_agents(true).expect("agents").len()
    }

    #[tokio::test]
    async fn starts_by_itself_once_the_awaited_merge_request_is_merged() {
        let env = Env::new();
        env.forge.set(MR, merged(MergeRequestState::Open));
        env.service
            .plan_launch(&input(&env, "Export"), vec![after_merge()])
            .expect("plan");
        env.service.advance_launches().await.expect("waiting");
        assert_eq!(agent_count(&env), 0);
        let channel = env.service.channel_views(false).expect("channels").remove(0);
        assert_eq!(channel.state, ChannelState::Planned);

        env.forge.set(MR, merged(MergeRequestState::Merged));
        env.service.advance_launches().await.expect("ready");
        let agent = env.store.list_agents(true).expect("agents").remove(0);
        assert_eq!(agent.channel.expect("channel").id, channel.id);
        assert!(env.store.list_launches().expect("launches").is_empty());
    }

    #[tokio::test]
    async fn refuses_a_workflow_that_could_never_start_the_day_it_is_planned() {
        let env = Env::new();
        let mut input = input(&env, "Export");
        input["steps"] = json!(["implementation"]);
        assert!(refusal(env.service.plan_launch(&input, vec![after_merge()])).contains("parcours refusé"));
        assert!(refusal(env.service.hold_launch(&input)).contains("parcours refusé"));
        assert!(env.service.channel_views(false).expect("channels").is_empty());
    }

    #[tokio::test]
    async fn asks_once_when_the_awaited_merge_request_is_closed_without_a_merge() {
        let env = Env::new();
        env.forge.set(MR, merged(MergeRequestState::Closed));
        env.service
            .plan_launch(&input(&env, "Export"), vec![after_merge()])
            .expect("plan");
        for _ in 0..2 {
            env.service.advance_launches().await.expect("advance");
        }
        assert_eq!(agent_count(&env), 0);
        assert_eq!(env.store.open_cards().expect("cards").len(), 1);
        assert!(
            env.store.list_launches().expect("launches")[0]
                .view
                .problem
                .as_deref()
                .is_some_and(|problem| problem.contains(MR))
        );
    }

    #[tokio::test]
    async fn follows_the_work_of_an_agent_after_it_left_the_board() {
        let env = Env::new();
        let agent = env.launch_with(&["tache"]).await;
        env.store
            .add_merge_requests(&agent.id, &[MR.to_owned()])
            .expect("merge request");
        env.forge.set(MR, merged(MergeRequestState::Open));
        let condition = ConditionInput {
            agent_id: Some(agent.id.clone()),
            ..ConditionInput::default()
        };
        env.service
            .plan_launch(&input(&env, "Export"), vec![condition])
            .expect("plan");
        env.service.archive(&agent.id).expect("archive");
        env.service.advance_launches().await.expect("waiting");
        assert_eq!(agent_count(&env), 1);
        env.forge.set(MR, merged(MergeRequestState::Merged));
        env.service.advance_launches().await.expect("ready");
        assert_eq!(agent_count(&env), 2);
    }

    #[tokio::test]
    async fn opens_no_more_sessions_by_itself_than_the_master_allows() {
        let env = Env::new();
        env.service.set_setting(&everywhere(SESSIONS, "1")).expect("setting");
        env.launch_default().await;
        let now = ConditionInput {
            at: Some("2026-01-01T09:00:00Z".to_owned()),
            ..ConditionInput::default()
        };
        env.service
            .plan_launch(&input(&env, "Export"), vec![now])
            .expect("plan");
        env.service.advance_launches().await.expect("full");
        assert_eq!(agent_count(&env), 1);
        // The master asking for it is not held by that limit.
        let launch = env.store.list_launches().expect("launches").remove(0);
        env.service.start_launch(&launch.view.id).await.expect("start");
        assert_eq!(agent_count(&env), 2);
    }

    #[tokio::test]
    async fn holds_a_big_launch_until_the_master_accepts_it() {
        let env = Env::new();
        for (answer, count) in [(CardAnswerInput::Refuse, 0), (CardAnswerInput::Approve, 1)] {
            env.service.hold_launch(&input(&env, "Refonte")).expect("hold");
            assert_eq!(agent_count(&env), 0);
            env.service.advance_launches().await.expect("advance");
            let card = open_card(&env, CardKind::Confirmation);
            env.service.answer_card(&card.id, answer).await.expect("answer");
            assert_eq!(agent_count(&env), count);
            assert!(env.store.list_launches().expect("launches").is_empty());
        }
    }

    #[tokio::test]
    async fn resumes_what_a_restart_interrupted_but_not_what_waits_for_the_master() {
        let env = Env::new();
        let working = env.launch_default().await;
        let waiting = env
            .launch(CreateAgentInput {
                ticket_ref: "PROJ-225".to_owned(),
                steps: Some(planned(&["tache"])),
                ..env.launch_input()
            })
            .await;
        env.service.ask_user(&waiting.id, "Quel délai ?").expect("ask");
        env.service.shutdown();
        env.service.recover_after_restart().expect("recover");
        let opened = env.terminals.count();
        env.service.set_setting(&everywhere(RESUME, OFF)).expect("setting");
        env.service.resume_interrupted().expect("off");
        assert_eq!(env.terminals.count(), opened);
        env.service.set_setting(&everywhere(RESUME, ON)).expect("setting");
        env.service.resume_interrupted().expect("on");
        assert_eq!(env.terminals.count(), opened + 1);
        assert_eq!(env.agent(&working.id).status, AgentStatus::Working);
        assert_eq!(env.agent(&waiting.id).status, AgentStatus::Waiting);
    }
}

#[tokio::test]
async fn plays_the_welcome_until_it_is_done() {
    let env = Env::new();
    assert_eq!(env.service.onboarding_step().expect("step"), OnboardingStep::Discover);
    env.service.set_onboarding_step(OnboardingStep::Done).expect("done");
    assert_eq!(env.service.onboarding_step().expect("step"), OnboardingStep::Done);
    assert!(env.messages().is_empty(), "nothing was converted: nothing to sum up");
}
