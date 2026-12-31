// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The plan of Atlas: the open tasks sorted together when something changed, those that need nothing
//! from the master started in their order, and what there is to tell him of them in one message.

use std::sync::{MutexGuard, PoisonError};

use atlas_link::settings::{FIXES, POOL, TO_REVIEW};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;

use crate::clock::parse_iso;
use crate::contract::{MessageAction, TaskAuthor, TaskKind, TaskPriority, TaskState};
use crate::error::{Result, refuse};
use crate::language::tr;
use crate::store::{AgentRecord, MessageExtras, TaskNews, TaskRecord};

use super::tasks::{TaskInput, text};
use super::{AgentService, Errand, ThreadMessage, Wakeup};

/// How long nothing changes before the plan is made again: changes come in bursts.
const SETTLED_AFTER: Duration = Duration::minutes(1);
/// The same when changes keep coming.
const SETTLED_AT_MOST: Duration = Duration::minutes(5);
/// Before a plan that failed, or left tasks out, is made again.
const RETRY_AFTER: Duration = Duration::minutes(15);
/// Between two messages about the tasks: what is urgent does not wait for the next one.
const TOLD_EVERY: Duration = Duration::hours(1);
/// How long a channel has to launch the agent of its task before its session counts for nothing.
const HANDED_OVER_FOR: Duration = Duration::minutes(15);
/// Lines of one part of a message, past which the page of the tasks says more.
const MOST_LINES: usize = 8;

#[derive(Debug, Default)]
pub(super) struct Planning {
    /// The first change the plan does not know of, and the last one.
    asked_at: Option<DateTime<Utc>>,
    changed_at: Option<DateTime<Utc>>,
    is_running: bool,
    /// When the master last heard of the tasks.
    told_at: Option<DateTime<Utc>>,
}

impl Planning {
    fn is_settled(&self, now: DateTime<Utc>) -> bool {
        let is_past = |at: Option<DateTime<Utc>>, delay: Duration| at.is_some_and(|at| now - at >= delay);
        is_past(self.changed_at, SETTLED_AFTER) || is_past(self.asked_at, SETTLED_AT_MOST)
    }
}

/// What the plan makes of a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Next {
    /// Atlas does it, at its place in the plan.
    Atlas,
    Master,
    Wait,
    Outdated,
    Duplicate,
    Done,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    pub task_id: String,
    pub next: Next,
    /// The task a duplicate goes into.
    pub into: Option<String>,
    #[serde(flatten)]
    pub content: TaskInput,
}

impl TaskRecord {
    /// Whether the plan may change its state: the master put it off, and only he brings it back.
    fn is_kept_waiting(&self) -> bool {
        self.state == TaskState::Waiting && self.content.is_placed
    }
}

/// The queue once the plan `wanted` is applied: the tasks the master placed stay where they are, the
/// others fill the places around them, those the plan left out last.
fn reordered(queue: &[TaskRecord], wanted: &[String]) -> Vec<String> {
    let place = |task: &TaskRecord| wanted.iter().position(|id| *id == task.id).unwrap_or(usize::MAX);
    let mut others: Vec<&TaskRecord> = queue.iter().filter(|task| !task.content.is_placed).collect();
    others.sort_by_key(|task| place(task));
    let mut others = others.into_iter();
    queue
        .iter()
        .filter_map(|task| {
            if task.content.is_placed {
                Some(task)
            } else {
                others.next()
            }
        })
        .map(|task| task.id.clone())
        .collect()
}

impl AgentService {
    fn planning(&self) -> MutexGuard<'_, Planning> {
        self.0.planning.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Something the plan must know of happened.
    pub(super) fn ask_for_plan(&self) {
        let now = self.now();
        let mut planning = self.planning();
        planning.asked_at.get_or_insert(now);
        planning.changed_at = Some(now);
    }

    /// Asks for the plan a stop of Atlas left unmade.
    pub fn plan_again(&self) -> Result<()> {
        if self.has_unsorted_tasks()? {
            self.ask_for_plan();
        }
        Ok(())
    }

    fn has_unsorted_tasks(&self) -> Result<bool> {
        let is_unsorted = |task: &TaskRecord| task.state == TaskState::Planned && !task.content.is_sorted;
        Ok(self.store().open_tasks()?.iter().any(is_unsorted))
    }

    /// Has a session sort the tasks again once the changes settle.
    pub(super) fn make_plan(&self) -> Result<()> {
        if self.planning().is_running || !self.planning().is_settled(self.now()) || !self.has_quota()? {
            return Ok(());
        }
        let is_to_sort = |task: &TaskRecord| task.state != TaskState::Running;
        let has_tasks = self.store().open_tasks()?.iter().any(is_to_sort);
        let mut planning = self.planning();
        (planning.asked_at, planning.changed_at) = (None, None);
        planning.is_running = has_tasks && self.send_wakeup(Wakeup::Errand(Errand::Plan));
        Ok(())
    }

    /// The session that made the plan is over, whether or not it got to its end.
    pub fn end_plan(&self) -> Result<()> {
        let has_left_out = self.has_unsorted_tasks()?;
        let mut planning = self.planning();
        planning.is_running = false;
        if has_left_out && planning.asked_at.is_none() {
            let at = self.now() + RETRY_AFTER - SETTLED_AFTER;
            (planning.asked_at, planning.changed_at) = (Some(at), Some(at));
        }
        Ok(())
    }

    /// Applies what a session made of the tasks, in the order it wants them done. `is_order` is an
    /// order of the master: what it names comes first, and the later plans keep it there. What is
    /// refused is said, the rest holds.
    pub fn apply_plan(&self, entries: Vec<PlanEntry>, is_order: bool) -> Result<String> {
        let mut wanted = Vec::new();
        let mut lines = Vec::new();
        for entry in entries {
            let id = entry.task_id.clone();
            match self.plan_task(entry, is_order) {
                Ok(()) => wanted.push(id),
                Err(error) => lines.push(format!("Refused, taskId {id}: {error}")),
            }
        }
        let queue = self.planned_tasks()?;
        let queue = if is_order {
            let (mut first, others): (Vec<_>, Vec<_>) = queue
                .into_iter()
                .map(|task| task.id)
                .partition(|id| wanted.contains(id));
            first.sort_by_key(|id| wanted.iter().position(|named| named == id));
            first.extend(others);
            first
        } else {
            reordered(&queue, &wanted)
        };
        self.rank(&queue)?;
        if lines.is_empty() {
            lines.push("Plan kept.".to_owned());
        }
        let open = self.store().open_tasks()?;
        let left_out = open
            .iter()
            .filter(|task| task.state == TaskState::Planned && !task.content.is_sorted);
        lines.extend(left_out.map(|task| format!("Still to sort: {}, taskId {}", task.content.title, task.id)));
        Ok(lines.join("\n"))
    }

    fn plan_task(&self, entry: PlanEntry, is_order: bool) -> Result<()> {
        let mut task = self.store().require_task(&entry.task_id)?;
        if !task.state.is_open() || task.state == TaskState::Running {
            refuse!(
                "cette tâche est déjà lancée ou terminée",
                "this task is already started or over"
            );
        }
        let mut input = entry.content;
        if task.is_kept_waiting() && !is_order {
            refuse!(
                "le master l'a reportée lui-même, elle revient à sa date",
                "the master put it off himself, it comes back on its date"
            );
        }
        match entry.next {
            Next::Duplicate => {
                let Some(into) = entry.into else {
                    refuse!("into : la tâche qui reste", "into: the task that stays");
                };
                return self.merge_tasks(&task.id, &into).map(drop);
            }
            Next::Done => {
                task.state = TaskState::Done;
                return self.save_and_tell(&task).map(drop);
            }
            Next::Outdated => {
                if task.content.is_placed {
                    refuse!("le master a choisi de la garder", "the master chose to keep it");
                }
                let Some(reason) = text(input.reason) else {
                    refuse!("reason : pourquoi elle est dépassée", "reason: why it is outdated");
                };
                task.content.reason = Some(reason);
                task.content.conditions.clear();
                task.content.is_outdated = true;
                task.content.is_sorted = true;
                task.state = TaskState::Yours;
                return self.save_and_tell(&task).map(drop);
            }
            Next::Atlas => {
                input.can_do_alone = Some(true);
                input.after = Some(Vec::new());
            }
            Next::Master => {
                input.can_do_alone = Some(false);
                input.after = Some(Vec::new());
            }
            Next::Wait => {
                let has_new = input.after.as_ref().is_some_and(|after| !after.is_empty());
                if !has_new && task.content.conditions.is_empty() {
                    refuse!(
                        "after : ce qui la fera revenir, qu'Atlas puisse vérifier",
                        "after: what brings it back, which Atlas can check"
                    );
                }
                if !has_new {
                    input.after = None;
                }
                input.can_do_alone = None;
            }
        }
        self.fill_task(&mut task, input)?;
        if is_order && task.state == TaskState::Planned {
            task.content.is_placed = true;
        }
        self.save_and_tell(&task).map(drop)
    }

    /// The tasks Atlas takes care of, in the order of the plan.
    fn planned_tasks(&self) -> Result<Vec<TaskRecord>> {
        let mut tasks = self.store().open_tasks()?;
        tasks.retain(|task| task.state == TaskState::Planned);
        tasks.sort_by_key(|task| task.content.rank);
        Ok(tasks)
    }

    fn rank(&self, queue: &[String]) -> Result<()> {
        for (rank, id) in (0..).zip(queue) {
            let mut task = self.store().require_task(id)?;
            if task.content.rank != rank {
                task.content.rank = rank;
                self.save_and_tell(&task)?;
            }
        }
        Ok(())
    }

    /// The master gives a task its place, which the plan keeps.
    pub(super) fn move_task(&self, mut task: TaskRecord, position: usize) -> Result<()> {
        if task.state != TaskState::Planned {
            refuse!("cette tâche n'est pas dans le plan", "this task is not in the plan");
        }
        task.content.is_placed = true;
        self.save_and_tell(&task)?;
        let mut queue: Vec<String> = self.planned_tasks()?.into_iter().map(|task| task.id).collect();
        queue.retain(|id| *id != task.id);
        queue.insert(position.min(queue.len()), task.id);
        self.rank(&queue)
    }

    /// Whether Atlas may do this task without the master. The words of someone outside never start
    /// work by themselves, and an idea that is not his is his to approve.
    pub(super) fn may_do_alone(&self, task: &TaskRecord) -> Result<bool> {
        let repo_path = task.repo_path.as_deref();
        if task.is_from_outside() || !self.is_on_in(POOL, repo_path)? {
            return Ok(false);
        }
        let mut origins = task.content.origins.iter();
        if origins.any(|origin| origin.author == TaskAuthor::Master) {
            return Ok(true);
        }
        match task.content.kind {
            TaskKind::Report => Ok(true),
            TaskKind::Fix => self.is_on_in(FIXES, repo_path),
            TaskKind::Change => Ok(false),
        }
    }

    /// Whether one more session may work without the master, one being kept for what he asks.
    fn has_spare_session(&self) -> Result<bool> {
        if !self.has_room()? {
            return Ok(false);
        }
        let mut busy = self.working_sessions()?;
        for task in self.store().open_tasks()? {
            let started_at = task.content.started_at.as_deref().and_then(parse_iso);
            let is_recent = started_at.is_some_and(|at| self.now() - at < HANDED_OVER_FOR);
            if task.state == TaskState::Running
                && task.content.is_autonomous
                && is_recent
                && self.agents_of_task(&task)?.is_empty()
            {
                busy += 1;
            }
        }
        // With a single session allowed, it works while the master asks for nothing.
        Ok(busy + 1 < self.session_limit()?.max(2))
    }

    /// Starts what Atlas can do without the master, in the order of the plan. What opens a merge
    /// request waits while enough of them are to be reviewed.
    pub(super) fn start_from_plan(&self) -> Result<Vec<ThreadMessage>> {
        let mut started = Vec::new();
        if !self.has_quota()? {
            return Ok(started);
        }
        let to_review = |task: &TaskRecord| {
            task.state == TaskState::Running && task.content.is_autonomous && task.content.kind != TaskKind::Report
        };
        let mut count = self.store().open_tasks()?.iter().filter(|task| to_review(task)).count();
        let limit = usize::try_from(self.number_setting(TO_REVIEW)?).unwrap_or(usize::MAX);
        for mut task in self.planned_tasks()? {
            if !task.content.is_sorted {
                continue;
            }
            if !self.may_do_alone(&task)? {
                // The master took that freedom back, or a text from outside was merged into it.
                task.state = TaskState::Yours;
                self.save_and_tell(&task)?;
                continue;
            }
            let is_report = task.content.kind == TaskKind::Report;
            if !is_report && count >= limit {
                continue;
            }
            if !self.has_spare_session()? {
                break;
            }
            task.content.is_autonomous = true;
            started.push(self.start_task(task, None)?);
            count += usize::from(!is_report);
        }
        Ok(started)
    }

    /// Keeps the news of a work Atlas started by itself for its next message about the tasks. False
    /// when the work is not one of those.
    pub(super) fn keep_news(&self, agent: &AgentRecord, words: &str) -> Result<bool> {
        let Some(channel) = &agent.channel else {
            return Ok(false);
        };
        let tasks = self.store().tasks_of_channel(&channel.id)?;
        let is_its_own = |task: &TaskRecord| {
            task.content.is_autonomous && task.content.started_at.as_ref() <= Some(&agent.created_at)
        };
        let Some(mut task) = tasks.into_iter().rfind(is_its_own) else {
            return Ok(false);
        };
        task.content.news = Some(words.to_owned());
        self.store().save_task(&task)?;
        Ok(true)
    }

    /// What the master does not know yet of the tasks.
    fn untold_tasks(&self) -> Result<Vec<(TaskNews, TaskRecord)>> {
        let news = |task: &TaskRecord| {
            let content = &task.content;
            if content.news.is_some() {
                return Some(TaskNews::Delivered);
            }
            match task.state {
                TaskState::Running if content.is_autonomous && content.told != Some(TaskNews::Delivered) => {
                    Some(TaskNews::Started)
                }
                // Done by its channel itself, without an agent whose end would have been told.
                TaskState::Done if content.told == Some(TaskNews::Started) && content.kind == TaskKind::Report => {
                    Some(TaskNews::Delivered)
                }
                TaskState::Yours if content.is_outdated => Some(TaskNews::Outdated),
                TaskState::Yours => Some(TaskNews::Asked),
                _ => None,
            }
            .filter(|news| content.told != Some(*news))
        };
        let tasks = self.shown_tasks()?.into_iter();
        Ok(tasks.filter_map(|task| Some((news(&task)?, task))).collect())
    }

    /// Tells the master of his tasks in one message, at most once in a while, or leaves it to the
    /// next point of the day. Only what is urgent comes before.
    pub(super) fn tell_of_tasks(&self) -> Result<()> {
        let now = self.now();
        let (is_planning, told_at) = {
            let planning = self.planning();
            (planning.is_running || planning.asked_at.is_some(), planning.told_at)
        };
        // The plan may answer by itself what would be asked now.
        if is_planning {
            return Ok(());
        }
        let is_time = told_at.is_none_or(|at| now - at >= TOLD_EVERY) && !self.is_point_coming()?;
        let mut untold = self.untold_tasks()?;
        if !is_time {
            untold.retain(|(news, task)| *news == TaskNews::Asked && task.content.priority == TaskPriority::High);
        }
        if untold.is_empty() {
            return Ok(());
        }
        let words = words_of(&untold);
        let has_outdated = untold.iter().any(|(news, _)| *news == TaskNews::Outdated);
        let extras = MessageExtras {
            actions: vec![MessageAction::Tasks],
            suggestions: has_outdated
                .then(|| tr!("Abandonne les tâches dépassées", "Give up the outdated tasks"))
                .into_iter()
                .collect(),
            ..MessageExtras::default()
        };
        let is_asking = untold.iter().any(|(news, _)| *news == TaskNews::Asked);
        self.mark_told(&untold)?;
        if is_time {
            self.planning().told_at = Some(now);
        }
        self.post_message(&words, None, extras)?;
        if is_asking {
            self.notify(&words.replace("**", ""))?;
        }
        Ok(())
    }

    fn mark_told(&self, untold: &[(TaskNews, TaskRecord)]) -> Result<()> {
        for (news, told) in untold {
            let Some(mut task) = self.store().get_task(&told.id)? else {
                continue;
            };
            task.content.told = Some(*news);
            // One that came since is still to tell.
            if task.content.news == told.content.news {
                task.content.news = None;
            }
            self.store().save_task(&task)?;
        }
        Ok(())
    }

    /// What was kept for the point under way.
    pub fn news_for_point(&self) -> Result<PointNews> {
        let untold = self.untold_tasks()?;
        let line = |(news, task): &(TaskNews, TaskRecord)| {
            let what = match news {
                TaskNews::Started => "You started by yourself",
                TaskNews::Delivered => "Done",
                TaskNews::Asked => "Waits for him",
                TaskNews::Outdated => "Looks outdated, for him to give up or keep",
            };
            // A session reads this one.
            format!("{what}: {}", line_of(*news, &task.clone().without_raw_text()))
        };
        Ok(PointNews {
            lines: untold.iter().map(line).collect(),
            untold,
        })
    }

    /// The point told what was kept for it.
    pub fn end_point(&self, news: &PointNews) -> Result<()> {
        self.planning().told_at = Some(self.now());
        self.mark_told(&news.untold)
    }
}

/// What a point of the day tells of the tasks.
#[derive(Debug, Default)]
pub struct PointNews {
    pub lines: Vec<String>,
    untold: Vec<(TaskNews, TaskRecord)>,
}

/// One task as a line says it.
fn line_of(news: TaskNews, task: &TaskRecord) -> String {
    let content = &task.content;
    let title = &content.title;
    let detail = match news {
        TaskNews::Started => None,
        TaskNews::Delivered => match &content.news {
            Some(words) => return words.clone(),
            None => Some(tr!(
                "c'est fait, le résultat est dans son channel.",
                "done, the result is in its channel."
            )),
        },
        TaskNews::Asked => content.missing.clone(),
        TaskNews::Outdated => content.reason.clone(),
    };
    match detail {
        Some(detail) => tr!("**{title}** : {detail}", "**{title}**: {detail}"),
        None => format!("**{title}**"),
    }
}

/// What the master reads of these tasks: a sentence for one, else a list under what it calls for.
fn words_of(untold: &[(TaskNews, TaskRecord)]) -> String {
    if let [(news, task)] = untold {
        let line = line_of(*news, task);
        return match news {
            TaskNews::Started => tr!("Je m'occupe de {line}.", "I am taking care of {line}."),
            TaskNews::Delivered => line,
            TaskNews::Asked if task.content.missing.is_some() => {
                tr!("Il me faut votre réponse. {line}", "I need your answer. {line}")
            }
            TaskNews::Asked => tr!(
                "Je la lance si vous êtes d'accord : {line}.",
                "I start it if you agree: {line}."
            ),
            TaskNews::Outdated => tr!(
                "Cette tâche me semble dépassée, je l'abandonne ? {line}",
                "This task looks outdated, shall I give it up? {line}"
            ),
        };
    }
    let part = |news: TaskNews, name: String| {
        let lines: Vec<String> = untold
            .iter()
            .filter(|(of, _)| *of == news)
            .map(|(_, task)| format!("- {}", line_of(news, task)))
            .collect();
        if lines.is_empty() {
            return None;
        }
        let left = lines.len().saturating_sub(MOST_LINES);
        let mut shown = lines.into_iter().take(MOST_LINES).collect::<Vec<_>>().join("\n");
        if left > 0 {
            shown.push_str(&tr!(
                "\n- et {left} de plus dans Tâches",
                "\n- and {left} more under Tasks"
            ));
        }
        Some(format!("**{name}**\n{shown}"))
    };
    [
        part(TaskNews::Delivered, tr!("C'est fait", "Done")),
        part(
            TaskNews::Asked,
            tr!("J'attends votre réponse", "I wait for your answer"),
        ),
        part(TaskNews::Started, tr!("Je m'en occupe", "I am on it")),
        part(
            TaskNews::Outdated,
            tr!(
                "Me semblent dépassées, je les abandonne ?",
                "Look outdated, shall I give them up?"
            ),
        ),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n\n")
}

#[cfg(test)]
mod tests {
    use atlas_link::settings::{OFF, SESSIONS};
    use serde_json::{Value, json};

    use super::*;
    use crate::contract::{CreateAgentInput, SettingInput, SettingScope, TaskDecision};
    use crate::service::news::{News, NewsEvent};
    use crate::testing::Env;

    fn save(env: &Env, input: Value) -> String {
        let input = serde_json::from_value(input).expect("input");
        env.service.save_task(None, input, None, true).expect("task");
        let tasks = env.store.open_tasks().expect("tasks");
        tasks.last().expect("task").id.clone()
    }

    fn plan(env: &Env, entries: Value) -> String {
        let entries = serde_json::from_value(entries).expect("entries");
        env.service.apply_plan(entries, false).expect("plan")
    }

    fn state(env: &Env, id: &str) -> TaskState {
        env.store.require_task(id).expect("task").state
    }

    fn queue(env: &Env) -> Vec<String> {
        let tasks = env.service.planned_tasks().expect("tasks").into_iter();
        tasks.map(|task| task.content.title).collect()
    }

    fn set(env: &Env, key: &str, value: &str) {
        env.service
            .set_setting(&SettingInput {
                key: key.to_owned(),
                value: Some(value.to_owned()),
                scope: SettingScope::Everywhere,
            })
            .expect("setting");
    }

    /// Lets a minute pass, then advances as the daemon does. A plan that was asked for is over.
    async fn advance(env: &Env) -> usize {
        env.clock.advance_minutes(1);
        let started = env.service.advance_tasks().await.expect("advance").len();
        env.service.end_plan().expect("plan");
        started
    }

    #[tokio::test]
    async fn starts_alone_what_may_be_and_leaves_the_rest_to_the_master() {
        let env = Env::new();
        set(&env, SESSIONS, "10");
        let task = |title: &str, kind: &str| json!({ "title": title, "kind": kind, "canDoAlone": true });
        let mut asked = task("Refonte demandée", "change");
        asked["isAskedByMaster"] = json!(true);
        let mut outside = task("Bug d'un ticket", "fix");
        outside["source"] = json!({ "label": "GitHub, team/shop 12" });
        let inputs = [
            task("Bug", "fix"),
            task("Audit", "report"),
            asked,
            task("Idée", "change"),
            outside,
        ];
        let ids = inputs.map(|input| save(&env, input));
        assert_eq!(advance(&env).await, 3);
        assert_eq!(
            ids.map(|id| state(&env, &id)),
            [
                TaskState::Running,
                TaskState::Running,
                TaskState::Running,
                TaskState::Yours,
                TaskState::Yours
            ]
        );
    }

    #[tokio::test]
    async fn starts_nothing_unsorted_nor_anything_once_the_master_took_the_freedom_back() {
        let env = Env::new();
        let sorted = save(&env, json!({ "title": "Bug", "kind": "fix", "canDoAlone": true }));
        let new = save(&env, json!({ "title": "Nouvelle", "kind": "fix" }));
        set(&env, POOL, OFF);
        assert_eq!(advance(&env).await, 0);
        set(&env, POOL, atlas_link::settings::ON);
        assert_ne!(state(&env, &sorted), TaskState::Running);
        assert_eq!(state(&env, &new), TaskState::Planned);
        advance(&env).await;
        assert_eq!(state(&env, &new), TaskState::Planned);
    }

    #[tokio::test]
    async fn stops_opening_merge_requests_to_review_but_not_making_reports() {
        let env = Env::new();
        set(&env, SESSIONS, "10");
        set(&env, TO_REVIEW, "1");
        for (title, kind) in [
            ("Bug 1", "fix"),
            ("Bug 2", "fix"),
            ("Audit 1", "report"),
            ("Audit 2", "report"),
        ] {
            save(&env, json!({ "title": title, "kind": kind, "canDoAlone": true }));
        }
        assert_eq!(advance(&env).await, 3);
        assert_eq!(queue(&env), ["Bug 2"]);
    }

    #[tokio::test]
    async fn keeps_a_session_for_the_master() {
        let env = Env::new();
        for title in ["Audit 1", "Audit 2", "Audit 3"] {
            save(&env, json!({ "title": title, "kind": "report", "canDoAlone": true }));
        }
        assert_eq!(advance(&env).await, 2);
        assert_eq!(queue(&env), ["Audit 3"]);
    }

    #[tokio::test]
    async fn sorts_the_others_around_the_tasks_the_master_placed() {
        let env = Env::new();
        let ids = ["A", "B", "C", "D"].map(|title| save(&env, json!({ "title": title, "kind": "fix" })));
        let [a, b, c, d] = &ids;
        let in_order = |ids: [&String; 4]| json!(ids.map(|id| json!({ "taskId": id, "next": "atlas" })));
        plan(&env, in_order([a, b, c, d]));
        assert_eq!(queue(&env), ["A", "B", "C", "D"]);
        let first = TaskDecision::Move { position: 0 };
        env.service.decide_task(d, &first).expect("move");
        assert_eq!(queue(&env), ["D", "A", "B", "C"]);
        plan(&env, in_order([c, b, a, d]));
        assert_eq!(queue(&env), ["D", "C", "B", "A"]);
    }

    #[tokio::test]
    async fn never_calls_outdated_again_a_task_the_master_chose_to_keep() {
        let env = Env::new();
        let id = save(&env, json!({ "title": "Ancien export", "kind": "fix" }));
        let outdated = json!([{ "taskId": id, "next": "outdated", "reason": "L'écran n'existe plus." }]);
        plan(&env, outdated.clone());
        assert_eq!(state(&env, &id), TaskState::Yours);
        env.service.decide_task(&id, &TaskDecision::Reopen).expect("kept");
        plan(&env, outdated);
        assert_eq!(state(&env, &id), TaskState::Planned);
    }

    #[tokio::test]
    async fn refuses_what_the_plan_may_not_do_and_applies_the_rest() {
        let env = Env::new();
        let [ready, vague, put_off, left_out] =
            ["Prête", "Vague", "Reportée", "Oubliée"].map(|title| save(&env, json!({ "title": title, "kind": "fix" })));
        let later = TaskDecision::Later {
            at: "2099-01-01T09:00:00+01:00".to_owned(),
        };
        env.service.decide_task(&put_off, &later).expect("later");
        let answer = plan(
            &env,
            json!([
                { "taskId": ready, "next": "atlas" },
                { "taskId": vague, "next": "wait", "reason": "Plus tard." },
                { "taskId": put_off, "next": "atlas" },
            ]),
        );
        for named in [&vague, &left_out] {
            assert!(answer.contains(named.as_str()), "{answer}");
        }
        assert!(env.store.require_task(&ready).expect("task").content.is_sorted);
        assert_eq!(state(&env, &vague), TaskState::Planned);
        assert_eq!(state(&env, &put_off), TaskState::Waiting);
    }

    #[tokio::test]
    async fn tells_everything_in_one_message_then_waits_unless_it_is_urgent() {
        let env = Env::new();
        let ids = ["Remises", "Ancien export", "Bug"].map(|title| save(&env, json!({ "title": title, "kind": "fix" })));
        plan(
            &env,
            json!([
                { "taskId": ids[0], "next": "master", "missing": "Le taux est de 5 ou de 10 % ?" },
                { "taskId": ids[1], "next": "outdated", "reason": "L'écran n'existe plus." },
                { "taskId": ids[2], "next": "atlas" },
            ]),
        );
        for _ in 0..2 {
            advance(&env).await;
        }
        let messages = env.messages();
        assert_eq!(messages.len(), 1);
        for told in ["Le taux est de 5 ou de 10 % ?", "L'écran n'existe plus.", "**Bug**"] {
            assert!(messages[0].text.contains(told), "{}", messages[0].text);
        }

        let ask = |priority: &str, title: &str| {
            save(
                &env,
                json!({ "title": title, "priority": priority, "canDoAlone": false, "missing": "Laquelle ?" }),
            );
        };
        ask("normal", "Couleur");
        for _ in 0..2 {
            advance(&env).await;
        }
        assert_eq!(env.messages().len(), 1);
        ask("high", "Fuite");
        for _ in 0..2 {
            advance(&env).await;
        }
        let messages = env.messages();
        assert_eq!(messages.len(), 2);
        assert!(messages[1].text.contains("Fuite") && !messages[1].text.contains("Couleur"));
        env.clock.advance_minutes(60);
        advance(&env).await;
        assert!(env.last_message().text.contains("Couleur"));
    }

    #[tokio::test]
    async fn keeps_the_news_of_a_work_nobody_asked_for_until_its_next_message() {
        let env = Env::new();
        let id = save(&env, json!({ "title": "Bug", "kind": "fix", "canDoAlone": true }));
        for _ in 0..2 {
            advance(&env).await;
        }
        assert_eq!(env.messages().len(), 1);
        let agent = env
            .launch(CreateAgentInput {
                channel_id: env.store.require_task(&id).expect("task").channel_id,
                ..env.launch_input()
            })
            .await;
        let news = News {
            agent_id: agent.id,
            event: NewsEvent::Opened,
        };
        let words = "Le bug est corrigé, la MR vous attend.";
        env.service.tell_news(&news, Some(words)).expect("news");
        advance(&env).await;
        let is_told = || env.messages().iter().any(|message| message.text.contains(words));
        assert!(!is_told());
        env.clock.advance_minutes(60);
        advance(&env).await;
        assert!(env.last_message().text.contains(words), "{}", env.last_message().text);
    }
}
