// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tasks that need nothing from the master: Atlas judges each one, keeps those it can do whole,
//! and does them one at a time while he is busy elsewhere.

use std::sync::PoisonError;

use atlas_link::settings::POOL;
use chrono::Duration;

use crate::clock::{iso, parse_iso};
use crate::contract::{MessageAction, MessageKind, TaskPriority, TaskState};
use crate::error::Result;
use crate::language::tr;
use crate::store::{MessageExtras, TaskRecord};

use super::{AgentService, Errand, ThreadMessage};

/// How long a judgement holds: what a task needed then may be known since.
const JUDGED_FOR: Duration = Duration::days(3);
/// Without a word of the master for this long, he is not in the middle of something with Atlas.
const IDLE_AFTER: Duration = Duration::minutes(10);

impl AgentService {
    /// Whether Atlas may do this task without the master. The words of someone outside never start
    /// work by themselves.
    pub(super) fn may_do_alone(&self, task: &TaskRecord) -> Result<bool> {
        Ok(!task.is_from_outside() && self.is_on_in(POOL, task.repo_path.as_deref())?)
    }

    /// Has a session judge the next task that waits for the master: those that just came back
    /// first, since he is told of them once it is done.
    pub(super) fn judge_next_task(&self) -> Result<()> {
        if !self.has_quota()? {
            return Ok(());
        }
        let mut judging = self.0.judging.lock().unwrap_or_else(PoisonError::into_inner);
        if judging.is_some() {
            return Ok(());
        }
        let is_stale = |judged_at: &String| parse_iso(judged_at).is_none_or(|at| self.now() - at > JUDGED_FOR);
        let mut candidates = Vec::new();
        for task in self.store().open_tasks()? {
            if matches!(task.state, TaskState::Proposed | TaskState::Due)
                && task.content.judged_at.as_ref().is_none_or(is_stale)
                && self.may_do_alone(&task)?
            {
                candidates.push(task);
            }
        }
        let next = candidates.into_iter().max_by_key(|task| task.content.is_returning);
        if let Some(task) = next {
            *judging = Some(task.id.clone());
            self.send_errand(Errand::Judge { task_id: task.id });
        }
        Ok(())
    }

    /// The session that judged a task is over, whether or not it said anything of it.
    pub fn end_judgement(&self, task_id: &str) -> Result<()> {
        *self.0.judging.lock().unwrap_or_else(PoisonError::into_inner) = None;
        if let Some(mut task) = self.store().get_task(task_id)? {
            task.content.judged_at = Some(iso(self.now()));
            self.store().save_task(&task)?;
        }
        Ok(())
    }

    /// Tells the master once of all the tasks that came back and need him.
    pub(super) fn tell_returned_tasks(&self) -> Result<()> {
        let mut returned = self.store().open_tasks()?;
        returned.retain(|task| task.state == TaskState::Due && task.content.is_returning);
        let can_judge = self.has_quota()?;
        for task in &returned {
            if can_judge && task.content.judged_at.is_none() && self.may_do_alone(task)? {
                return Ok(());
            }
        }
        for task in &mut returned {
            task.content.is_returning = false;
            self.store().save_task(task)?;
        }
        let missing = |task: &TaskRecord| task.content.missing.clone();
        let words = match returned.as_slice() {
            [] => return Ok(()),
            [task] => {
                let title = &task.content.title;
                match missing(task) {
                    Some(missing) => tr!(
                        "Je peux m'y remettre pour **{title}**, mais il me manque quelque chose : {missing}",
                        "I can get back to **{title}**, but I am missing something: {missing}"
                    ),
                    None => tr!(
                        "On avait mis **{title}** de côté : c'est le bon moment pour s'y remettre, dites-moi si je la lance.",
                        "We had put **{title}** aside: now is the time to get back to it, tell me if I start it."
                    ),
                }
            }
            tasks => {
                let lines: Vec<_> = tasks
                    .iter()
                    .map(|task| match missing(task) {
                        Some(missing) => format!("- **{}** : {missing}", task.content.title),
                        None => format!("- **{}**", task.content.title),
                    })
                    .collect();
                tr!(
                    "{} tâches qu'on avait mises de côté reviennent, dites-moi lesquelles je lance :\n{}",
                    "{} tasks we had put aside are back, tell me which ones I start:\n{}",
                    tasks.len(),
                    lines.join("\n")
                )
            }
        };
        let extras = MessageExtras {
            actions: vec![MessageAction::Tasks],
            ..MessageExtras::default()
        };
        self.post_message(&words, None, extras)?;
        self.notify(&words.replace("**", ""))?;
        Ok(())
    }

    /// Starts the next task of the pool when nothing else calls: the master is not talking to Atlas,
    /// there is room, and the one started before is over.
    pub(super) fn start_from_pool(&self) -> Result<Option<ThreadMessage>> {
        let tasks = self.store().open_tasks()?;
        let is_busy = tasks
            .iter()
            .any(|task| task.state == TaskState::Running && task.content.is_autonomous);
        let mut ready = Vec::new();
        for mut task in tasks {
            if task.state != TaskState::Pool {
                continue;
            }
            if self.may_do_alone(&task)? {
                ready.push(task);
            } else {
                // The master took that freedom back, or a text from outside was merged into it.
                task.state = TaskState::Due;
                self.save_and_tell(&task)?;
            }
        }
        let next = ready.into_iter().min_by_key(|task| match task.content.priority {
            TaskPriority::High => 0,
            TaskPriority::Normal => 1,
            TaskPriority::Low => 2,
        });
        let Some(task) = next else {
            return Ok(None);
        };
        let spoke_at = self.store().last_master_message_at()?;
        let is_idle = spoke_at
            .and_then(|at| parse_iso(&at))
            .is_none_or(|at| self.now() - at >= IDLE_AFTER);
        if is_busy || !is_idle || !self.has_quota()? || !self.has_room()? {
            return Ok(None);
        }
        self.start_alone(task).map(Some)
    }

    /// Starts a task nobody asked for now, and says so.
    pub(super) fn start_alone(&self, mut task: TaskRecord) -> Result<ThreadMessage> {
        let title = task.content.title.clone();
        task.content.is_autonomous = true;
        let message = self.start_task(task, None)?;
        let channel = message.channel_id.clone();
        let extras = MessageExtras {
            kind: Some(MessageKind::Notice),
            actions: channel
                .map(|channel_id| MessageAction::Channel { channel_id })
                .into_iter()
                .collect(),
            ..MessageExtras::default()
        };
        self.post_message(
            &tr!(
                "**{title}** ne demande rien de vous : je m'y mets maintenant.",
                "**{title}** needs nothing from you: I am starting on it now."
            ),
            None,
            extras,
        )?;
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use atlas_link::settings::OFF;
    use serde_json::{Value, json};

    use super::*;
    use crate::contract::{MessageRole, SettingInput, SettingScope};
    use crate::service::Wakeup;
    use crate::service::tasks::TaskInput;
    use crate::testing::{DAY_MINUTES, Env};

    fn input(value: Value) -> TaskInput {
        serde_json::from_value(value).expect("input")
    }

    fn save(env: &Env, value: Value) -> String {
        let answer = env.service.save_task(None, input(value), None).expect("task");
        answer.rsplit(' ').next().expect("id").to_owned()
    }

    fn state(env: &Env, id: &str) -> TaskState {
        env.store.require_task(id).expect("task").state
    }

    /// Advances the tasks, each one Atlas judges being said to be what `verdict` answers of its id.
    async fn judge(env: &Env, verdict: impl Fn(&str) -> Value) {
        let mut wakeups = env.wakeups();
        for _ in 0..4 {
            env.service.advance_tasks().await.expect("advance");
            while let Ok(wakeup) = wakeups.try_recv() {
                if let Wakeup::Errand(Errand::Judge { task_id }) = wakeup {
                    let verdict = input(verdict(&task_id));
                    env.service.save_task(Some(&task_id), verdict, None).expect("verdict");
                    env.service.end_judgement(&task_id).expect("judged");
                }
            }
        }
    }

    #[tokio::test]
    async fn does_by_itself_one_at_a_time_what_needs_nothing_from_the_master() {
        let env = Env::new();
        let ids = [("Index", "low"), ("Libellés", "high")]
            .map(|(title, priority)| save(&env, json!({ "title": title, "priority": priority })));
        env.clock.advance_minutes(DAY_MINUTES);
        judge(&env, |_| json!({ "canDoAlone": true })).await;
        assert_eq!(
            ids.each_ref().map(|id| state(&env, id)),
            [TaskState::Pool, TaskState::Running]
        );
        let messages = env.messages();
        assert_eq!(messages.len(), 1);
        assert!(messages[0].text.starts_with("**Libellés**"), "{}", messages[0].text);
        // The next one follows once it is over.
        let channel_id = env.store.require_task(&ids[1]).expect("task").channel_id;
        env.service
            .archive_channel(&channel_id.expect("channel"))
            .expect("archive");
        for _ in 0..2 {
            env.service.advance_tasks().await.expect("advance");
        }
        assert_eq!(state(&env, &ids[0]), TaskState::Running);
    }

    #[tokio::test]
    async fn asks_the_master_only_for_what_is_missing() {
        let env = Env::new();
        let ids = ["Remises", "Index"].map(|title| save(&env, json!({ "title": title })));
        env.clock.advance_minutes(DAY_MINUTES);
        judge(&env, |id| {
            if *id == ids[0] {
                json!({ "canDoAlone": false, "missing": "Le taux est de 5 ou de 10 % ?" })
            } else {
                json!({ "canDoAlone": true })
            }
        })
        .await;
        assert_eq!(
            ids.each_ref().map(|id| state(&env, id)),
            [TaskState::Due, TaskState::Running]
        );
        let texts: Vec<_> = env.messages().into_iter().map(|message| message.text).collect();
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert!(texts.iter().any(|text| text.contains("Le taux est de 5 ou de 10 % ?")));
    }

    #[tokio::test]
    async fn waits_while_the_master_talks_to_it() {
        let env = Env::new();
        env.store
            .add_message(MessageRole::User, "Où en est-on ?", None, MessageExtras::default())
            .expect("message");
        let id = save(&env, json!({ "title": "Index", "canDoAlone": true }));
        env.service.advance_tasks().await.expect("advance");
        assert_eq!(state(&env, &id), TaskState::Pool);
        env.clock.advance_minutes(10);
        env.service.advance_tasks().await.expect("advance");
        assert_eq!(state(&env, &id), TaskState::Running);
    }

    #[tokio::test]
    async fn never_does_alone_what_comes_from_outside_nor_what_the_master_keeps_for_himself() {
        let env = Env::new();
        let outside = json!({ "title": "Bug", "canDoAlone": true, "source": { "label": "GitHub, team/shop 12" } });
        let outside = save(&env, outside);
        let kept = save(&env, json!({ "title": "Index", "canDoAlone": true }));
        assert_eq!(state(&env, &outside), TaskState::Waiting);
        env.service
            .set_setting(&SettingInput {
                key: POOL.to_owned(),
                value: Some(OFF.to_owned()),
                scope: SettingScope::Everywhere,
            })
            .expect("setting");
        env.service.advance_tasks().await.expect("advance");
        assert_eq!(state(&env, &kept), TaskState::Due);
    }
}
