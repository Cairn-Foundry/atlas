// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tools of the orchestrator: their inputs, what each one does and how the master reads it.

use std::sync::PoisonError;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::contract::{
    CardContent, CardKind, CatalogueChange, ChannelView, CreateAgentInput, MessageRole, PlannedStep, RepoInput,
    SettingInput, SettingScope, TaskDecision, TaskState, TaskView, ThreadView, inline_issues,
};
use crate::error::{Error, Result, refuse};
use crate::language::tr;
use crate::orchestrator::RunActions;
use crate::service::{AgentService, ConditionInput, PlanEntry, SUGGESTION_LIMIT, tidy_board};
use crate::store::{AgentRecord, NewCard, Store, to_agent_view};

use super::{
    DEFAULT_TERMINAL_LINES, Hands, TERMINAL_LINES, arguments, describe_agent_line, require_agent, required, to_json,
};

#[derive(Deserialize)]
struct RepoNote {
    repo: Option<String>,
    note: String,
}

#[derive(Deserialize)]
struct RepoNotes {
    repo: Option<String>,
    notes: Vec<String>,
}

#[derive(Deserialize)]
struct RepoCommand {
    repo: String,
    command: Option<String>,
}

#[derive(Deserialize)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentOnly {
    agent_id: String,
}

fn approved_by_default() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApproveStep {
    agent_id: String,
    #[serde(default = "approved_by_default")]
    approved: bool,
    reason: String,
    steps: Option<Vec<PlannedStep>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangeWorkflow {
    agent_id: String,
    steps: Vec<PlannedStep>,
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StopAgent {
    agent_id: String,
    reason: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResumeAgent {
    agent_id: String,
    prompt: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadTerminal {
    agent_id: String,
    lines: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendToAgent {
    agent_id: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NotifyMaster {
    text: String,
    agent_id: Option<String>,
}

#[derive(Deserialize)]
struct ProposeCatalogueChange {
    change: CatalogueChange,
    reason: String,
}

#[derive(Deserialize)]
struct Broadcast {
    text: String,
}

/// What `launch_agent` takes besides the launch itself.
#[derive(Deserialize)]
struct LaunchTiming {
    #[serde(default)]
    after: Vec<ConditionInput>,
    size: Option<WorkSize>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum WorkSize {
    Small,
    Medium,
    Large,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LaunchOnly {
    launch_id: String,
}

#[derive(Deserialize)]
struct ListChannels {
    #[serde(default)]
    archived: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewChannelInput {
    title: String,
    summary: Option<String>,
    project: Option<String>,
    ticket_ref: Option<String>,
    #[serde(default)]
    is_asked_by_master: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RouteMessage {
    channel_id: String,
    text: String,
}

/// The channel a tool is about: the one of the session when it names none.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelOnly {
    channel_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DescribeChannel {
    channel_id: Option<String>,
    title: Option<String>,
    summary: Option<String>,
    ticket_ref: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChangeSetting {
    key: String,
    value: Option<String>,
    project: Option<String>,
    channel_id: Option<String>,
}

#[derive(Deserialize)]
struct ShowCard {
    kind: CardKind,
    #[serde(flatten)]
    content: CardContent,
}

#[derive(Deserialize)]
struct SuggestReplies {
    replies: Vec<String>,
}

#[derive(Deserialize)]
struct ListTasks {
    #[serde(default)]
    ended: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MergeTasks {
    task_id: String,
    into: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PlanTasks {
    tasks: Vec<PlanEntry>,
    #[serde(default)]
    is_order_of_master: bool,
}

#[derive(Deserialize)]
struct ScriptOnly {
    script: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HabitOnly {
    habit_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FollowUpOnly {
    follow_up_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DecideTask {
    task_id: String,
    decision: DecisionName,
    at: Option<String>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum DecisionName {
    Start,
    Later,
    Done,
    Drop,
    Reopen,
}

/// One task on one line: what it asks for and when it comes back.
fn describe_task_line(service: &AgentService, task: &TaskView) -> String {
    let state = match task.state {
        TaskState::Planned if !task.is_sorted => "new, not sorted yet",
        TaskState::Planned => "you do it, in this order",
        TaskState::Running => "under way",
        TaskState::Waiting => "waiting",
        TaskState::Yours if task.is_outdated => "outdated for you, the master has not said",
        TaskState::Yours => "waits for the master",
        TaskState::Done | TaskState::Dropped => task.state.as_str(),
    };
    let mut facts = vec![
        task.title.clone(),
        state.to_owned(),
        task.kind.as_str().to_owned(),
        format!("priority {}", task.priority.as_str()),
        format!("from {}", task.origins[0].author.as_str()),
    ];
    facts.extend(task.project.iter().map(|project| format!("project {project}")));
    facts.extend(task.origins[0].label.clone());
    if task.state == TaskState::Waiting {
        let conditions = task.conditions.iter();
        facts.extend(conditions.map(|condition| service.describe_condition(condition)));
    }
    facts.extend(task.missing.iter().map(|missing| format!("he must say: {missing}")));
    facts.extend(task.reason.clone());
    facts.extend((!task.summary.is_empty()).then(|| task.summary.clone()));
    facts.push(format!("taskId {}", task.id));
    facts.join(" | ")
}

/// One channel on one line, as short as the line of an agent.
fn describe_channel_line(channel: &ChannelView) -> String {
    let optional = |name: &str, value: &Option<String>| {
        value
            .as_ref()
            .map(|value| format!(" | {name} {value}"))
            .unwrap_or_default()
    };
    let state = serde_json::to_value(channel.state).unwrap_or_default();
    format!(
        "{}{}{} | {}{} | {} agent(s) at work, {} card(s) waiting for the master | last activity {}{} | channelId {}",
        channel.title,
        optional("project", &channel.project),
        optional("ticket", &channel.ticket_ref),
        state.as_str().unwrap_or_default(),
        optional("detail", &channel.state_detail),
        channel.agent_count,
        channel.waiting_count,
        channel.active_at,
        optional("summary:", &channel.summary),
        channel.id
    )
}

/// The latest exchanges of a channel, its cards, what was decided and what waits.
pub(super) fn describe_thread(thread: &ThreadView) -> String {
    let mut lines = Vec::new();
    for message in &thread.messages {
        let author = match &message.sender {
            Some(sender) => sender.describe(),
            None if message.role == MessageRole::User => "Master".to_owned(),
            None => "Atlas".to_owned(),
        };
        let card = message
            .card_id
            .as_ref()
            .and_then(|id| thread.cards.iter().find(|card| &card.id == id));
        let mut line = format!("{author}: {}", message.text);
        if let Some(card) = card {
            line.push_str(&format!(
                "[{} card, {}] {}",
                card.kind.as_str(),
                card.state.as_str(),
                card.content.title
            ));
            if let Some(answer) = &card.answer {
                line.push_str(&format!(" -> answered: {answer}"));
            }
        }
        lines.push(line);
    }
    lines.extend(thread.decisions.iter().map(|decision| {
        let choice = decision.correction.as_ref().unwrap_or(&decision.choice);
        format!("Decided: {}: {choice}", decision.subject)
    }));
    lines.extend(thread.launches.iter().map(|launch| {
        let problem = launch.problem.as_deref().unwrap_or("waits for its conditions");
        format!("Planned launch: {} ({problem}) | launchId {}", launch.title, launch.id)
    }));
    if lines.is_empty() {
        return "Nothing in this channel yet.".to_owned();
    }
    lines.join("\n")
}

/// The channel a tool names, else the one of the session.
fn channel_of(hands: &Hands, named: Option<String>) -> Result<String> {
    match named.filter(|id| !id.is_empty()).or_else(|| hands.thread.clone()) {
        Some(id) => Ok(id),
        None => refuse!(
            "channelId : requis depuis le fil principal",
            "channelId: required from the main thread"
        ),
    }
}

/// Has the answer of the run lead to a channel it put work in.
fn lead_to(hands: &Hands, channel_id: &str) {
    if let Some(notes) = &hands.actions {
        let channels = &mut notes.lock().unwrap_or_else(PoisonError::into_inner).channels;
        if !channels.iter().any(|known| known == channel_id) {
            channels.push(channel_id.to_owned());
        }
    }
}

/// What a new branch is named after, which only the session knows how to say.
fn require_branch_name(hands: &Hands, launch: &CreateAgentInput) -> Result<()> {
    let is_given = |value: &Option<String>| value.as_deref().is_some_and(|value| !value.trim().is_empty());
    let is_elsewhere = is_given(&launch.branch)
        || is_given(&launch.worktree_path)
        || launch.in_place == Some(true)
        || is_given(&launch.mr_url);
    let catalogue = hands.service.catalogue();
    let has_commits = launch.steps.iter().flatten().any(|step| {
        catalogue
            .get(&step.brick)
            .is_some_and(|brick| brick.requires_clean_tree)
    });
    // An accent gives away a name that is not in English.
    let is_named = is_given(&launch.branch_type)
        && launch
            .branch_name
            .as_deref()
            .is_some_and(|name| !name.trim().is_empty() && name.is_ascii());
    if is_elsewhere || !has_commits || is_named {
        return Ok(());
    }
    Err(Error::refusal(
        "This work creates a branch: give branchType (feat, fix, refactor, chore, docs...) and branchName, two to four English words in camelCase that say what changes, for example fix and roundCartTotal. Both in English, whatever language the master speaks.",
    ))
}

async fn launch_agent(hands: &Hands, mut input: Value) -> Result<String> {
    let tool = "launch_agent";
    if let (Some(thread), Some(fields)) = (&hands.thread, input.as_object_mut()) {
        match fields.get("channelId").and_then(Value::as_str) {
            Some(elsewhere) if elsewhere != thread => {
                return Err(Error::refusal(
                    "The work of a channel stays in it: leave channelId out. Work about another subject goes to its channel with route_message.",
                ));
            }
            _ => drop(fields.insert("channelId".to_owned(), json!(thread))),
        }
    }
    let timing: LaunchTiming = arguments(tool, input.clone())?;
    let launch = arguments::<CreateAgentInput>(tool, input.clone())?
        .validated()
        .map_err(|issues| Error::refusal(inline_issues(&issues, true)))?;
    if launch.steps.is_none() {
        refuse!("steps : le parcours est requis", "steps: the workflow is required");
    }
    if launch.reason.is_none() {
        refuse!(
            "reason : la raison du parcours est requise",
            "reason: the reason for the workflow is required"
        );
    }
    require_branch_name(hands, &launch)?;
    if let Some(channel_id) = &launch.channel_id {
        lead_to(hands, channel_id);
    }
    if !timing.after.is_empty() {
        return hands.service.plan_launch(&input, timing.after);
    }
    if timing.size == Some(WorkSize::Large)
        && let Some(held) = hands.service.hold_launch(&input)?
    {
        return Ok(held);
    }
    let agent = hands.service.launch(launch).await?;
    if let Some(channel) = &agent.channel {
        lead_to(hands, &channel.id);
    }
    Ok(format!("Launched. {}", describe_agent_line(&agent, true)))
}

/// The tools of the channels, the settings and the cards; none for a tool that is not one of them.
fn call_thread_tool(hands: &Hands, tool: &str, input: Value) -> Result<Option<String>> {
    let service = &hands.service;
    let thread = hands.thread.as_deref();
    Ok(Some(match tool {
        "list_channels" => {
            let input: ListChannels = arguments(tool, input)?;
            let channels = service.channel_views(input.archived)?;
            let lines: Vec<String> = channels.iter().map(describe_channel_line).collect();
            if lines.is_empty() {
                "No channel.".to_owned()
            } else {
                lines.join("\n")
            }
        }
        "read_channel" => {
            let input: ChannelOnly = arguments(tool, input)?;
            let id = channel_of(hands, input.channel_id)?;
            describe_thread(&service.thread(Some(&id), None, None)?)
        }
        "create_channel" => {
            let input: NewChannelInput = arguments(tool, input)?;
            if thread.is_some() && !input.is_asked_by_master {
                return Err(Error::refusal(
                    "The work agreed on in this channel stays in it, however many tasks or agents it takes: launch_agent without a channelId, once per piece of work. Another channel only when the master asks for one in words: isAskedByMaster.",
                ));
            }
            let channel = service.create_channel(
                &input.title,
                false,
                input.project.as_deref(),
                input.ticket_ref.as_deref(),
            )?;
            if input.summary.is_some() {
                service.describe_channel(&channel.id, None, input.summary.as_deref(), None)?;
            }
            lead_to(hands, &channel.id);
            format!("Channel opened. channelId {}", channel.id)
        }
        "route_message" => {
            let input: RouteMessage = arguments(tool, input)?;
            required("text", &input.text)?;
            if thread == Some(input.channel_id.as_str()) {
                refuse!(
                    "ce message est déjà dans ce channel",
                    "this message is already in this channel"
                );
            }
            hands.orchestrator.route(thread, &input.channel_id, &input.text)?
        }
        "describe_channel" => {
            let input: DescribeChannel = arguments(tool, input)?;
            service.describe_channel(
                &channel_of(hands, input.channel_id)?,
                input.title.as_deref(),
                input.summary.as_deref(),
                input.ticket_ref.as_deref(),
            )?
        }
        "archive_channel" => {
            let input: ChannelOnly = arguments(tool, input)?;
            service.archive_channel_aloud(&channel_of(hands, input.channel_id)?, thread)?;
            "Channel archived, and shown to the master with an undo.".to_owned()
        }
        "list_settings" => to_json(&service.setting_views()?)?,
        "change_setting" => {
            let input: ChangeSetting = arguments(tool, input)?;
            let scope = match (input.project, input.channel_id) {
                (_, Some(id)) => SettingScope::Channel { id },
                (Some(name), None) => SettingScope::Project { name },
                (None, None) => SettingScope::Everywhere,
            };
            service.ask_setting(
                SettingInput {
                    key: input.key,
                    value: input.value,
                    scope,
                },
                thread,
            )?
        }
        "show_card" => {
            let input: ShowCard = arguments(tool, input)?;
            required("title", &input.content.title)?;
            // The others stand for something Atlas holds itself: an agent, an action, a setting.
            if !matches!(
                input.kind,
                CardKind::Question
                    | CardKind::Plan
                    | CardKind::Result
                    | CardKind::Exploration
                    | CardKind::Content
                    | CardKind::Report
            ) {
                refuse!(
                    "kind : question, plan, result, exploration, content ou report",
                    "kind: question, plan, result, exploration, content or report"
                );
            }
            let board = input.content.board.map(tidy_board);
            if (input.kind == CardKind::Report) != board.as_ref().is_some_and(|board| !board.topics.is_empty()) {
                refuse!(
                    "board : au moins un sujet, pour un report seulement",
                    "board: at least one topic, for a report only"
                );
            }
            let is_content = input.kind == CardKind::Content;
            if is_content {
                required("body", input.content.body.as_deref().unwrap_or_default().trim())?;
            }
            let content = CardContent {
                command: None,
                step_id: None,
                version: None,
                setting: None,
                launch_id: None,
                board,
                ..input.content
            };
            service.post_card_message(
                NewCard {
                    channel_id: hands.thread.clone(),
                    agent_id: None,
                    kind: input.kind,
                    content,
                },
                "",
            )?;
            if is_content {
                return Ok(Some(
                    "The master sees the text with a button that copies it: do not repeat it in your answer."
                        .to_owned(),
                ));
            }
            "The master sees the card: do not repeat it. His answer comes back as his next message.".to_owned()
        }
        "suggest_replies" => {
            let input: SuggestReplies = arguments(tool, input)?;
            if input.replies.len() > SUGGESTION_LIMIT || input.replies.iter().any(|reply| reply.trim().is_empty()) {
                refuse!(
                    "replies : {SUGGESTION_LIMIT} au plus, aucune vide",
                    "replies: {SUGGESTION_LIMIT} at most, none empty"
                );
            }
            if let Some(notes) = &hands.actions {
                notes.lock().unwrap_or_else(PoisonError::into_inner).suggestions = input.replies;
            }
            "Offered under your answer.".to_owned()
        }
        "cancel_launch" => {
            let input: LaunchOnly = arguments(tool, input)?;
            service.cancel_launch(&input.launch_id)?;
            "Planned launch cancelled.".to_owned()
        }
        "list_tasks" => {
            let input: ListTasks = arguments(tool, input)?;
            let mut tasks = service.tasks_for_sessions()?;
            tasks.sort_by_key(|task| (task.state == TaskState::Planned).then_some(task.rank));
            let lines: Vec<String> = tasks
                .iter()
                .filter(|task| task.state.is_open() != input.ended)
                .map(|task| describe_task_line(service, task))
                .collect();
            if lines.is_empty() {
                "No task.".to_owned()
            } else {
                lines.join("\n")
            }
        }
        "save_task" => {
            let id = input.get("taskId").and_then(Value::as_str).map(str::to_owned);
            // The master said it, or a session that talks with him did.
            let is_in_conversation = hands.actions.is_some();
            service.save_task(id.as_deref(), arguments(tool, input)?, thread, is_in_conversation)?
        }
        "plan_tasks" => {
            let input: PlanTasks = arguments(tool, input)?;
            let is_order = input.is_order_of_master && hands.actions.is_some();
            service.apply_plan(input.tasks, is_order)?
        }
        "merge_tasks" => {
            let input: MergeTasks = arguments(tool, input)?;
            service.merge_tasks(&input.task_id, &input.into)?
        }
        "decide_task" => {
            let input: DecideTask = arguments(tool, input)?;
            if input.decision == DecisionName::Start && thread.is_some() {
                let message = service.start_task(hands.store.require_task(&input.task_id)?, thread)?;
                if message.channel_id.as_deref() == thread {
                    return Ok(Some(format!(
                        "Task started in this channel: do it here, with launch_agent and without a channelId when it calls for an agent.\n\n{}",
                        message.text
                    )));
                }
                hands.orchestrator.say(message)?;
                return Ok(Some(
                    "Task handed to a channel of its own, for its text comes from outside. Its session does it."
                        .to_owned(),
                ));
            }
            let decision = match input.decision {
                DecisionName::Start => TaskDecision::Start,
                DecisionName::Later => match input.at {
                    Some(at) => TaskDecision::Later { at },
                    None => refuse!("at : jusqu'à quand", "at: until when"),
                },
                DecisionName::Done => TaskDecision::Done,
                DecisionName::Drop => TaskDecision::Drop,
                DecisionName::Reopen => TaskDecision::Reopen,
            };
            match service.decide_task(&input.task_id, &decision)? {
                None => "Task updated.".to_owned(),
                Some(message) => {
                    hands.orchestrator.say(message)?;
                    "Task handed to its channel, whose session does it.".to_owned()
                }
            }
        }
        "list_habits" => to_json(&service.habit_views()?)?,
        "save_habit" => {
            let id = input.get("habitId").and_then(Value::as_str).map(str::to_owned);
            // An errand has no conversation: the settings show what it understood.
            let is_in_conversation = hands.actions.is_some();
            service.save_habit(id.as_deref(), arguments(tool, input)?, thread, is_in_conversation)?
        }
        "follow_up" => service.add_follow_up(arguments(tool, input)?, thread)?,
        "stop_follow_up" => {
            let input: FollowUpOnly = arguments(tool, input)?;
            if !service.end_follow_up(&input.follow_up_id)? {
                refuse!("ce suivi est déjà terminé", "this follow-up has already ended");
            }
            "No longer followed.".to_owned()
        }
        "remove_habit" => {
            let input: HabitOnly = arguments(tool, input)?;
            service.remove_habit(&input.habit_id)?;
            "Habit removed.".to_owned()
        }
        _ => return Ok(None),
    }))
}

pub(super) async fn call_orchestrator_tool(hands: &Hands, tool: &str, input: Value) -> Result<String> {
    if let Some(answer) = call_thread_tool(hands, tool, input.clone())? {
        return Ok(answer);
    }
    let (service, store) = (&hands.service, &hands.store);
    let projects = service.projects();
    let line = |agent: &AgentRecord| describe_agent_line(agent, service.has_live_session(&agent.id));
    match tool {
        "add_repo_note" => {
            let input: RepoNote = arguments(tool, input)?;
            match input.repo.as_deref().filter(|repo| !repo.is_empty()) {
                Some(repo) => to_json(&projects.add_note(repo, &input.note)?.notes),
                None => to_json(&projects.add_global_note(&input.note)?),
            }
        }
        "set_repo_notes" => {
            let input: RepoNotes = arguments(tool, input)?;
            match input.repo.as_deref().filter(|repo| !repo.is_empty()) {
                Some(repo) => to_json(&projects.set_notes(repo, &input.notes)?.notes),
                None => to_json(&projects.set_global_notes(&input.notes)?),
            }
        }
        "set_repo_setup" => {
            let input: RepoCommand = arguments(tool, input)?;
            to_json(&projects.set_setup(&input.repo, input.command.as_deref())?)
        }
        "set_repo_preview" => {
            let input: RepoCommand = arguments(tool, input)?;
            to_json(&projects.set_preview(&input.repo, input.command.as_deref())?)
        }
        "list_repos" => {
            to_json(&json!({ "notesForAllProjects": projects.list_global_notes()?, "repos": projects.list()? }))
        }
        "add_repo" => {
            let repo = projects.add(arguments::<RepoInput>(tool, input)?).await?;
            to_json(&repo)
        }
        "remove_repo" => {
            let input: Named = arguments(tool, input)?;
            projects.remove(&input.name)?;
            Ok(format!("Project {} removed.", input.name))
        }
        "list_agents" => {
            let lines: Vec<String> = store.list_agents(false)?.iter().map(line).collect();
            Ok(if lines.is_empty() {
                "No agent.".to_owned()
            } else {
                lines.join("\n")
            })
        }
        "get_agent" => {
            let input: AgentOnly = arguments(tool, input)?;
            let agent = require_agent(store, &input.agent_id)?;
            let mut detail = serde_json::to_value(to_agent_view(&agent, &service.catalogue()))?;
            if let Some(fields) = detail.as_object_mut() {
                // The report is for the master: the orchestrator reads the step fields it needs elsewhere, not twice.
                fields.remove("report");
                // The sums are for the master's popover: the steps already tell the orchestrator.
                fields.remove("summary");
                fields.insert("note".to_owned(), json!(agent.note));
                fields.insert(
                    "sessions".to_owned(),
                    serde_json::to_value(store.list_sessions(&agent.id)?)?,
                );
            }
            to_json(&detail)
        }
        "try_habit_script" => {
            let input: ScriptOnly = arguments(tool, input)?;
            service.try_habit_script(&input.script).await
        }
        "launch_agent" => launch_agent(hands, input).await,
        "start_launch" => {
            let input: LaunchOnly = arguments(tool, input)?;
            service.start_launch(&input.launch_id).await?;
            Ok("Launched, without waiting for its conditions.".to_owned())
        }
        "approve_step" => {
            let input: ApproveStep = arguments(tool, input)?;
            required("reason", &input.reason)?;
            require_agent(store, &input.agent_id)?;
            let agent = if input.approved {
                service.approve_step(&input.agent_id, &input.reason, input.steps.as_deref())?
            } else {
                service.reject_step(&input.agent_id, &input.reason)?
            };
            Ok(format!("Decision recorded. {}", line(&agent)))
        }
        "set_workflow" => {
            let input: ChangeWorkflow = arguments(tool, input)?;
            required("reason", &input.reason)?;
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "Workflow changed. {}",
                line(&service.set_workflow(&input.agent_id, &input.steps, &input.reason)?)
            ))
        }
        "stop_agent" => {
            let input: StopAgent = arguments(tool, input)?;
            required("reason", &input.reason)?;
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "Agent stopped. {}",
                describe_agent_line(&service.stop(&input.agent_id, &input.reason)?, false)
            ))
        }
        "jump_to_step" => {
            let input: ChangeWorkflow = arguments(tool, input)?;
            required("reason", &input.reason)?;
            if input.steps.is_empty() {
                refuse!("steps : au moins une brique", "steps: at least one brick");
            }
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "Agent moved on. {}",
                line(&service.jump_to(&input.agent_id, &input.steps, &input.reason)?)
            ))
        }
        "archive_agent" => {
            let input: AgentOnly = arguments(tool, input)?;
            require_agent(store, &input.agent_id)?;
            service.archive(&input.agent_id)?;
            Ok("Agent archived.".to_owned())
        }
        "resume_agent" => {
            let input: ResumeAgent = arguments(tool, input)?;
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "Session reopened. {}",
                describe_agent_line(&service.resume(&input.agent_id, input.prompt)?, true)
            ))
        }
        "restart_agent" => {
            let input: AgentOnly = arguments(tool, input)?;
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "New session. {}",
                describe_agent_line(&service.restart(&input.agent_id)?, true)
            ))
        }
        "read_agent_terminal" => {
            let input: ReadTerminal = arguments(tool, input)?;
            let lines = input.lines.unwrap_or(DEFAULT_TERMINAL_LINES);
            if !TERMINAL_LINES.contains(&lines) {
                refuse!(
                    "lines : entre {} et {}",
                    "lines: between {} and {}",
                    TERMINAL_LINES.start(),
                    TERMINAL_LINES.end()
                );
            }
            require_agent(store, &input.agent_id)?;
            let (command_line, screen) = service.read_terminal(&input.agent_id, lines)?;
            let screen = if screen.is_empty() { "(empty screen)" } else { &screen };
            Ok(format!(
                "Launch command:\n{command_line}\n\nEnd of the screen:\n{screen}"
            ))
        }
        "send_to_agent" => {
            let input: SendToAgent = arguments(tool, input)?;
            required("text", &input.text)?;
            require_agent(store, &input.agent_id)?;
            Ok(format!(
                "Message delivered. {}",
                line(&service.send_to_agent(&input.agent_id, &input.text)?)
            ))
        }
        "propose_catalogue_change" => {
            let input: ProposeCatalogueChange = arguments(tool, input)?;
            service.propose_catalogue_change(input.change, &input.reason)
        }
        "notify_master" => {
            let input: NotifyMaster = arguments(tool, input)?;
            required("text", &input.text)?;
            let is_habit = |notes: &RunActions| notes.lock().unwrap_or_else(PoisonError::into_inner).is_habit;
            if hands.actions.as_ref().is_some_and(is_habit) {
                return Err(Error::refusal(
                    "A habit speaks once, when it is done: write this in your answer, which notifies him.",
                ));
            }
            service.warn_master(&input.text, input.agent_id.as_deref())?;
            Ok("Master warned.".to_owned())
        }
        "broadcast" => {
            let input: Broadcast = arguments(tool, input)?;
            required("text", &input.text)?;
            Ok(format!(
                "Message broadcast to {} agent(s).",
                service.broadcast(&input.text)?
            ))
        }
        _ => Err(Error::refusal(format!("MCP error -32602: Tool {tool} not found"))),
    }
}

/// What a tool of the orchestrator that succeeded has done, as the master reads it; none for one
/// that only reads.
pub(super) fn describe_action(tool: &str, input: &Value, store: &Store) -> Result<Option<String>> {
    let text = |field: &str| input.get(field).and_then(Value::as_str).unwrap_or_default();
    let ticket = || -> Result<String> {
        let agent = store.get_agent(text("agentId"))?;
        Ok(agent.map_or_else(|| text("agentId").to_owned(), |agent| agent.ticket_ref))
    };
    let repo = text("repo");
    Ok(Some(match tool {
        "add_repo_note" if repo.is_empty() => tr!(
            "Note ajoutée à la mémoire de tous les projets",
            "Note added to the memory of all the projects"
        ),
        "add_repo_note" => tr!(
            "Note ajoutée à la mémoire du projet {repo}",
            "Note added to the memory of the project {repo}"
        ),
        "set_repo_notes" if repo.is_empty() => tr!(
            "Mémoire de tous les projets réécrite",
            "Memory of all the projects rewritten"
        ),
        "set_repo_notes" => tr!(
            "Mémoire du projet {repo} réécrite",
            "Memory of the project {repo} rewritten"
        ),
        "set_repo_setup" => tr!(
            "Commande d'installation du projet {repo} modifiée",
            "Setup command of the project {repo} changed"
        ),
        "set_repo_preview" => tr!(
            "Commande qui lance le projet {repo} modifiée",
            "Command that runs the project {repo} changed"
        ),
        "add_repo" => tr!("Projet {} déclaré", "Project {} declared", text("name")),
        "remove_repo" => tr!("Projet {} retiré", "Project {} removed", text("name")),
        "launch_agent" => {
            let what = if text("ticketRef").is_empty() {
                text("title")
            } else {
                text("ticketRef")
            };
            let is_kept = input
                .get("after")
                .and_then(Value::as_array)
                .is_some_and(|after| !after.is_empty())
                || text("size") == "large";
            if is_kept {
                tr!("Lancement de {what} demandé", "Launch of {what} asked for")
            } else {
                tr!("Agent lancé sur {what}", "Agent launched on {what}")
            }
        }
        "start_launch" => tr!("Lancement prévu démarré", "Planned launch started"),
        "cancel_launch" => tr!("Lancement prévu annulé", "Planned launch cancelled"),
        "save_task" => tr!("Tâche notée", "Task written down"),
        "plan_tasks" => tr!("Tâches ordonnées", "Tasks put in order"),
        "merge_tasks" => tr!("Deux tâches réunies", "Two tasks merged"),
        "decide_task" => tr!("Tâche mise à jour", "Task updated"),
        "save_habit" => tr!("Habitude notée", "Habit kept"),
        "follow_up" => tr!("Suivi mis en place : {}", "Followed: {}", text("about")),
        "stop_follow_up" => tr!("Suivi arrêté", "No longer followed"),
        "remove_habit" => tr!("Habitude retirée", "Habit removed"),
        "create_channel" => tr!("Channel {} ouvert", "Channel {} opened", text("title")),
        "route_message" => tr!("Message transmis à un channel", "Message handed to a channel"),
        "describe_channel" => tr!(
            "Description d'un channel mise à jour",
            "Description of a channel updated"
        ),
        "archive_channel" => tr!("Channel archivé", "Channel archived"),
        "change_setting" => tr!("Réglage {} demandé", "Setting {} asked for", text("key")),
        "show_card" => tr!("Carte affichée", "Card shown"),
        "approve_step" if input.get("approved").and_then(Value::as_bool) == Some(false) => {
            tr!(
                "Étape de {} renvoyée à l'agent",
                "Step of {} sent back to the agent",
                ticket()?
            )
        }
        "approve_step" => tr!("Étape de {} validée", "Step of {} approved", ticket()?),
        "set_workflow" => tr!("Parcours de {} modifié", "Workflow of {} changed", ticket()?),
        "stop_agent" => tr!("Agent {} arrêté", "Agent {} stopped", ticket()?),
        "jump_to_step" => tr!(
            "Agent {} déplacé à une autre étape",
            "Agent {} moved to another step",
            ticket()?
        ),
        "archive_agent" => tr!("Agent {} archivé", "Agent {} archived", ticket()?),
        "resume_agent" => tr!("Session de {} rouverte", "Session of {} reopened", ticket()?),
        "restart_agent" => tr!("Nouvelle session pour {}", "New session for {}", ticket()?),
        "send_to_agent" => tr!("Message envoyé à {}", "Message sent to {}", ticket()?),
        "propose_catalogue_change" => tr!("Changement du catalogue proposé", "Change to the catalogue proposed"),
        "notify_master" => tr!("Avertissement posté dans le fil", "Warning posted in the thread"),
        "broadcast" => tr!(
            "Message diffusé aux agents actifs",
            "Message broadcast to the active agents"
        ),
        _ => return Ok(None),
    }))
}
