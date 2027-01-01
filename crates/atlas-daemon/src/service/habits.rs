// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The habits: what the user wants Atlas to do by itself, the moments it watches for them, and
//! the ones whose moment came. A habit gives no permission: its run asks like any other.

use chrono::Duration;
use serde::Deserialize;

use crate::clock::{iso, parse_iso};
use crate::contract::{
    HabitState, HabitView, MergeRequestState, MessageAction, MessageTopic, PipelineState, UndoTarget,
};
use crate::error::{Result, refuse};
use crate::language::tr;
use crate::store::{
    AgentRecord, HabitContent, HabitEvent, HabitMoment, HabitRecord, MergeRequestRecord, MessageExtras,
};

use super::moments::{
    awaits_event, check_moments, is_event_time, is_watching, is_worth_catching_up, next_of, when_label,
};
use super::points::{detail_of, name_of, point_view};
use super::{AgentService, Event, Wakeup};

const TEXT_MAX_CHARS: usize = 1000;
/// Past it, a moment was missed: the machine was off or asleep, and the user is told so.
const LATE_AFTER: Duration = Duration::minutes(30);

/// A habit as a session writes it: a field left out keeps its value.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HabitInput {
    pub text: Option<String>,
    pub moments: Option<Vec<HabitMoment>>,
    pub since: Option<String>,
    pub until: Option<String>,
    pub action: Option<String>,
    pub condition: Option<String>,
    pub exception: Option<String>,
    pub project: Option<String>,
    pub script: Option<String>,
    /// Why Atlas cannot follow it.
    pub problem: Option<String>,
    pub is_on: Option<bool>,
}

/// A habit whose moment came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueHabit {
    pub id: String,
    pub content: HabitContent,
    pub project: Option<String>,
    /// When it should have been done, once that is long past.
    pub missed_at: Option<String>,
}

impl DueHabit {
    /// Whether the user expects to hear nothing when it found nothing.
    pub fn is_watching(&self) -> bool {
        is_watching(&self.content)
    }
}

fn clean_text(text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > TEXT_MAX_CHARS {
        refuse!(
            "habitude : de 1 à {TEXT_MAX_CHARS} caractères",
            "habit: from 1 to {TEXT_MAX_CHARS} characters"
        );
    }
    Ok(text.to_owned())
}

/// A field left out keeps its value, an empty one is taken away.
fn changed(new: Option<String>, old: Option<String>) -> Option<String> {
    match new {
        Some(new) => Some(new.trim().to_owned()).filter(|new| !new.is_empty()),
        None => old,
    }
}

impl AgentService {
    fn habit_view(&self, habit: HabitRecord) -> Result<HabitView> {
        let when = when_label(&habit.content);
        let project = self.habit_project(&habit.content)?;
        let point = point_view(&habit.content);
        let mut content = habit.content;
        if let Some(point) = content.point {
            content.text = name_of(point);
            content.action = Some(detail_of(point));
        }
        Ok(HabitView {
            id: habit.id,
            point,
            text: content.text,
            state: content.state,
            when,
            action: content.action,
            exception: content.exception,
            project,
            problem: content.problem,
            next_at: content.next_at.filter(|_| content.state == HabitState::On),
            script: content.script,
            last_run_at: content.last_run_at,
        })
    }

    fn habit_project(&self, content: &HabitContent) -> Result<Option<String>> {
        Ok(match &content.repo_path {
            Some(path) => self.projects().find_by_path(path)?.map(|repo| repo.name),
            None => None,
        })
    }

    pub fn habit_views(&self) -> Result<Vec<HabitView>> {
        self.store()
            .list_habits()?
            .into_iter()
            .map(|habit| self.habit_view(habit))
            .collect()
    }

    fn send_habit(&self, habit_id: &str) {
        self.send_wakeup(Wakeup::Habit(habit_id.to_owned()));
    }

    /// The user writes a habit in his words; the main session works out when it applies.
    pub fn write_habit(&self, words: &str) -> Result<HabitView> {
        let content = HabitContent::new(clean_text(words)?, HabitState::Reading);
        let habit = self.store().add_habit(content)?;
        self.emit(Event::Habits);
        self.send_habit(&habit.id);
        self.habit_view(habit)
    }

    /// The user changes the words of a habit, or turns it on or off.
    pub fn change_habit(&self, id: &str, text: Option<&str>, is_on: Option<bool>) -> Result<()> {
        let mut habit = self.store().require_habit(id)?;
        if text.is_some() && habit.content.point.is_some() {
            refuse!(
                "un point de la journée n'a que son heure et ses jours à régler",
                "a point of the day only has its time and its days to set"
            );
        }
        if let Some(text) = text {
            habit.content.text = clean_text(text)?;
            habit.content.state = HabitState::Reading;
            habit.content.next_at = None;
            habit.content.problem = None;
        } else if let Some(is_on) = is_on {
            self.turn_habit(&mut habit.content, is_on)?;
        }
        self.store().save_habit(&habit)?;
        self.emit(Event::Habits);
        if text.is_some() {
            self.send_habit(id);
        }
        Ok(())
    }

    fn turn_habit(&self, content: &mut HabitContent, is_on: bool) -> Result<()> {
        content.occurrences.clear();
        content.next_at = None;
        if !is_on {
            content.state = HabitState::Off;
            return Ok(());
        }
        check_moments(content)?;
        content.next_at = next_of(content, self.now());
        if content.next_at.is_none() && !awaits_event(content, self.now()) {
            refuse!(
                "cette habitude n'a plus aucun moment à venir : changez ses mots",
                "this habit has no moment left to come: change its words"
            );
        }
        content.state = HabitState::On;
        content.problem = None;
        content.script_failures = 0;
        Ok(())
    }

    pub fn remove_habit(&self, id: &str) -> Result<()> {
        if self.store().require_habit(id)?.content.point.is_some() {
            return self.change_habit(id, None, Some(false));
        }
        self.store().delete_habit(id)?;
        self.emit(Event::Habits);
        Ok(())
    }

    /// A session of the orchestrator writes a habit, or what it understood of the one it names. In
    /// a conversation, the user is shown what Atlas will do, with an undo for a new one.
    pub fn save_habit(
        &self,
        habit_id: Option<&str>,
        input: HabitInput,
        thread: Option<&str>,
        is_in_conversation: bool,
    ) -> Result<String> {
        let known = habit_id
            .filter(|id| !id.is_empty())
            .map(|id| self.store().require_habit(id))
            .transpose()?;
        let is_new = known.is_none();
        let mut habit = match known {
            Some(habit) => habit,
            None => HabitRecord {
                id: String::new(),
                content: HabitContent::new(clean_text(input.text.as_deref().unwrap_or_default())?, HabitState::On),
            },
        };
        let content = &mut habit.content;
        if content.point.is_some() {
            let moments = input.moments.as_deref().unwrap_or(&content.moments);
            if !matches!(moments, [HabitMoment::Daily { .. }]) || input.problem.is_some() || input.script.is_some() {
                refuse!(
                    "un point de la journée n'a qu'un moment daily et isOn à régler",
                    "a point of the day only has one daily moment and isOn to set"
                );
            }
        }
        if let Some(text) = &input.text {
            content.text = clean_text(text)?;
        }
        if let Some(name) = input.project {
            content.repo_path = match name.trim() {
                "" => None,
                name => match self.projects().find_by_reference(name)? {
                    Some(repo) => Some(repo.path),
                    None => refuse!("projet inconnu : {name}", "unknown project: {name}"),
                },
            };
        }
        content.moments = input.moments.unwrap_or(std::mem::take(&mut content.moments));
        content.since = changed(input.since, content.since.take());
        content.until = changed(input.until, content.until.take());
        content.action = changed(input.action, content.action.take());
        content.condition = changed(input.condition, content.condition.take());
        content.exception = changed(input.exception, content.exception.take());
        let script = changed(input.script, content.script.clone());
        if script != content.script {
            if let Some(script) = &script {
                self.check_script(script)?;
            }
            content.script = script;
            // What the former one kept says nothing to this one.
            content.script_memory = None;
        }
        match changed(input.problem, None) {
            Some(problem) => {
                content.state = HabitState::Unclear;
                content.problem = Some(problem);
                content.next_at = None;
            }
            None => {
                let is_on = input.is_on.unwrap_or(content.state != HabitState::Off);
                if is_on && content.moments.is_empty() {
                    refuse!(
                        "moments : dites quand l'habitude s'applique, ou problem",
                        "moments: say when the habit applies, or problem"
                    );
                }
                self.turn_habit(content, is_on)?;
            }
        }
        if is_new {
            habit = self.store().add_habit(habit.content)?;
        } else {
            self.store().save_habit(&habit)?;
        }
        self.emit(Event::Habits);
        if is_in_conversation {
            self.tell_habit(&habit, thread, is_new)?;
        }
        Ok(format!(
            "Habit saved. habitId {}. Watched: {}",
            habit.id,
            when_label(&habit.content).unwrap_or_else(|| "nothing".to_owned())
        ))
    }

    fn tell_habit(&self, habit: &HabitRecord, thread: Option<&str>, is_new: bool) -> Result<()> {
        let content = &habit.content;
        let what = content.action.as_deref().unwrap_or(&content.text);
        let words = match (&content.problem, content.state, when_label(content)) {
            (Some(problem), ..) => tr!("Habitude à préciser : {problem}", "Habit to clarify: {problem}"),
            (None, HabitState::Off, _) => tr!("Habitude coupée : {what}", "Habit turned off: {what}"),
            (None, _, when) => {
                let when = when.unwrap_or_default();
                tr!("Habitude notée. {when} : {what}", "Habit kept. {when}: {what}")
            }
        };
        let mut actions = vec![MessageAction::Habits];
        if is_new {
            actions.push(MessageAction::Undo {
                target: UndoTarget::Habit {
                    habit_id: habit.id.clone(),
                },
                is_undone: false,
            });
        }
        let extras = MessageExtras {
            actions,
            channel_id: thread.map(str::to_owned),
            ..MessageExtras::notice(MessageTopic::Habit)
        };
        self.post_message(&words, None, extras)?;
        Ok(())
    }

    /// Has the habits a stop of Atlas left half read, read again.
    pub fn read_habits_again(&self) -> Result<()> {
        for habit in self.store().list_habits()? {
            if habit.content.state == HabitState::Reading {
                self.send_habit(&habit.id);
            }
        }
        Ok(())
    }

    /// Closes the reading of a habit. One that is still to clarify is told in the main thread: the
    /// user may have left the page where he wrote it.
    pub fn close_habit_reading(&self, id: &str) -> Result<()> {
        let Some(mut habit) = self.store().get_habit(id)? else {
            return Ok(());
        };
        if habit.content.state == HabitState::Reading {
            habit.content.state = HabitState::Unclear;
            habit.content.problem = Some(tr!(
                "Je n'ai pas su dire quand l'appliquer. Précisez le moment ou l'événement.",
                "I could not tell when to apply it. Give the moment or the event."
            ));
            self.store().save_habit(&habit)?;
            self.emit(Event::Habits);
        }
        if habit.content.state == HabitState::Unclear {
            self.tell_habit(&habit, None, false)?;
        }
        Ok(())
    }

    /// Keeps what a reading of a merge request brought for the habits that wait for it.
    pub(super) fn note_merge_request_events(
        &self,
        agent: &AgentRecord,
        before: &MergeRequestRecord,
        after: &MergeRequestRecord,
    ) -> Result<()> {
        // A first reading tells how things stand, not what just happened.
        if before.checked_at.is_none() {
            return Ok(());
        }
        let last_note = |merge_request: &MergeRequestRecord| {
            merge_request
                .threads
                .iter()
                .map(|thread| thread.last_note_at.clone())
                .max()
        };
        let url = &after.url;
        if after.pipeline == Some(PipelineState::Failed) && before.pipeline != after.pipeline {
            self.note_event(
                agent,
                HabitEvent::PipelineFailed,
                &format!("the pipeline failed on {url}"),
            )?;
        }
        if after.state == Some(MergeRequestState::Merged) && before.state != after.state {
            self.note_event(agent, HabitEvent::Merged, &format!("merged: {url}"))?;
        }
        if last_note(after) > last_note(before) {
            self.note_event(agent, HabitEvent::Commented, &format!("new comment on {url}"))?;
        }
        Ok(())
    }

    /// Keeps something that happened to an agent for the habits that wait for it.
    pub(super) fn note_event(&self, agent: &AgentRecord, event: HabitEvent, words: &str) -> Result<()> {
        for mut habit in self.store().list_habits()? {
            let content = &mut habit.content;
            let is_awaited =
                |moment: &HabitMoment| matches!(moment, HabitMoment::Event { event: awaited, .. } if *awaited == event);
            let is_concerned = content.state == HabitState::On
                && content.repo_path.as_ref().is_none_or(|path| *path == agent.repo_path)
                && content.moments.iter().any(is_awaited);
            if is_concerned {
                let name = agent.full_name();
                content
                    .occurrences
                    .push(format!("{words} - {name}, agentId {}", agent.id));
                self.store().save_habit(&habit)?;
            }
        }
        Ok(())
    }

    /// The habits whose moment came, all together: the user hears of them in one message. Each
    /// moves on to its next time, so several missed times count for one.
    pub fn take_due_habits(&self) -> Result<Vec<DueHabit>> {
        // Left due, so they are caught up in one go once Atlas may act by itself again.
        if !self.has_quota()? {
            return Ok(Vec::new());
        }
        let now = self.now();
        let is_welcomed = self.is_welcomed()?;
        let mut due = Vec::new();
        for mut habit in self.store().list_habits()? {
            let content = &mut habit.content;
            if content.state != HabitState::On {
                continue;
            }
            let time = content
                .next_at
                .as_deref()
                .and_then(parse_iso)
                .filter(|next_at| *next_at <= now);
            // Still choosing his points.
            if content.point.is_some() && !is_welcomed {
                if time.is_some() {
                    content.next_at = next_of(content, now);
                    self.store().save_habit(&habit)?;
                }
                continue;
            }
            let has_event = !content.occurrences.is_empty() && is_event_time(content, now);
            if time.is_none() && !has_event {
                continue;
            }
            let missed_at = time.filter(|time| now - *time > LATE_AFTER);
            let is_worth = has_event || missed_at.is_none_or(|time| is_worth_catching_up(content, time, now));
            if is_worth {
                content.last_run_at = Some(iso(now));
                due.push(DueHabit {
                    id: habit.id.clone(),
                    content: content.clone(),
                    project: self.habit_project(content)?,
                    missed_at: missed_at.map(iso),
                });
                content.occurrences.clear();
            }
            if time.is_some() {
                content.next_at = next_of(content, now);
            }
            if content.next_at.is_none() && !awaits_event(content, now) {
                content.state = HabitState::Off;
            }
            self.store().save_habit(&habit)?;
        }
        if !due.is_empty() {
            self.emit(Event::Habits);
        }
        self.keep_one_point(&mut due)?;
        Ok(due)
    }
}

#[cfg(test)]
mod tests {
    use chrono::{Local, TimeZone, Utc};
    use serde_json::{Value, json};

    use super::*;
    use crate::testing::{Env, MR, reading, refusal};

    fn save(env: &Env, input: Value) -> String {
        env.service
            .save_habit(None, serde_json::from_value(input).expect("input"), None, false)
            .expect("habit");
        env.store.list_habits().expect("habits").pop().expect("habit").id
    }

    fn state(env: &Env, id: &str) -> HabitState {
        env.store.require_habit(id).expect("habit").content.state
    }

    /// The hour of the machine this many minutes after the clock of the tests starts, as a habit gives it.
    fn hour_in(minutes: i64) -> String {
        let start = Utc.with_ymd_and_hms(2026, 1, 1, 10, 0, 0).single().expect("start");
        let at = (start + Duration::minutes(minutes)).with_timezone(&Local);
        at.format("%H:%M").to_string()
    }

    #[tokio::test]
    async fn catches_up_the_times_it_missed_once() {
        let env = Env::new();
        let id = save(
            &env,
            json!({ "text": "Regarde mes tickets", "moments": [{ "type": "every", "minutes": 60 }] }),
        );
        assert!(env.service.take_due_habits().expect("early").is_empty());
        env.clock.advance_minutes(60);
        assert_eq!(env.service.take_due_habits().expect("on time")[0].missed_at, None);
        env.clock.advance_minutes(10 * 60);
        let late = env.service.take_due_habits().expect("late");
        assert_eq!(late.len(), 1);
        assert_eq!(late[0].missed_at.as_deref(), Some("2026-01-01T12:00:00.000Z"));
        assert!(env.service.take_due_habits().expect("done").is_empty());
        assert_eq!(state(&env, &id), HabitState::On);
    }

    #[tokio::test]
    async fn never_checks_outside_the_hours_it_was_given() {
        let env = Env::new();
        let moment = json!({ "type": "every", "minutes": 15, "from": hour_in(30), "to": hour_in(60) });
        save(&env, json!({ "text": "Les nouvelles MR", "moments": [moment] }));
        let mut checks = Vec::new();
        for minute in 0..120 {
            if !env.service.take_due_habits().expect("due").is_empty() {
                checks.push(minute);
            }
            env.clock.advance_minutes(1);
        }
        assert_eq!(checks, [30, 45, 60]);

        // The machine slept over the hours of the next day: they are not caught up in the evening.
        env.clock.advance_minutes(24 * 60);
        assert!(env.service.take_due_habits().expect("late").is_empty());
    }

    #[tokio::test]
    async fn tells_an_event_once_its_hours_open() {
        let env = Env::new();
        save(
            &env,
            json!({ "text": "CI cassée",
                "moments": [{ "type": "event", "event": "pipeline-failed", "from": hour_in(60) }] }),
        );
        let agent = env.launch_default().await;
        env.service
            .note_event(&agent, HabitEvent::PipelineFailed, "the pipeline failed")
            .expect("event");
        assert!(env.service.take_due_habits().expect("too early").is_empty());
        env.clock.advance_minutes(60);
        assert_eq!(
            env.service.take_due_habits().expect("due")[0].content.occurrences.len(),
            1
        );
        assert!(env.service.take_due_habits().expect("once").is_empty());
    }

    #[tokio::test]
    async fn turns_a_habit_with_a_single_date_off_once_it_is_done() {
        let env = Env::new();
        let id = save(
            &env,
            json!({ "text": "Relance-moi", "moments": [{ "type": "date", "at": "2026-01-01T11:00:00Z" }] }),
        );
        env.clock.advance_minutes(60);
        assert_eq!(env.service.take_due_habits().expect("due").len(), 1);
        assert_eq!(state(&env, &id), HabitState::Off);
        assert!(refusal(env.service.change_habit(&id, None, Some(true))).contains("aucun moment à venir"));
    }

    #[tokio::test]
    async fn applies_when_a_pipeline_breaks_and_not_while_it_stays_broken() {
        let env = Env::new();
        save(
            &env,
            json!({ "text": "CI cassée", "moments": [{ "type": "event", "event": "pipeline-failed" }] }),
        );
        let agent = env.launch_default().await;
        let record = |pipeline: PipelineState| MergeRequestRecord {
            url: MR.to_owned(),
            state: Some(MergeRequestState::Open),
            pipeline: Some(pipeline),
            threads: reading().threads,
            checked_at: Some("2026-01-01T10:00:00.000Z".to_owned()),
            ..MergeRequestRecord::default()
        };
        let (green, red) = (record(PipelineState::Success), record(PipelineState::Failed));
        let mut unread = green.clone();
        unread.checked_at = None;
        env.service
            .note_merge_request_events(&agent, &unread, &red)
            .expect("first");
        env.service.note_merge_request_events(&agent, &red, &red).expect("same");
        assert!(env.service.take_due_habits().expect("none").is_empty());
        env.service
            .note_merge_request_events(&agent, &green, &red)
            .expect("broken");
        let due = env.service.take_due_habits().expect("due");
        assert!(due[0].content.occurrences[0].contains(MR), "{due:?}");
        assert!(env.service.take_due_habits().expect("once").is_empty());
    }

    #[tokio::test]
    async fn asks_the_user_to_clarify_a_habit_nobody_could_read() {
        let env = Env::new();
        let mut wakeups = env.wakeups();
        let habit = env.service.write_habit("Fais au mieux").expect("habit");
        assert_eq!(habit.state, HabitState::Reading);
        let to_read = Wakeup::Habit(habit.id.clone());
        assert_eq!(wakeups.try_recv().expect("to read"), to_read);
        env.service.close_habit_reading(&habit.id).expect("closed");
        assert_eq!(state(&env, &habit.id), HabitState::Unclear);
        assert!(env.last_message().text.starts_with("Habitude à préciser"));
        env.service
            .change_habit(&habit.id, Some("Chaque matin, un point"), None)
            .expect("words");
        assert_eq!(state(&env, &habit.id), HabitState::Reading);
        assert_eq!(wakeups.try_recv().expect("read again"), to_read);
    }

    #[tokio::test]
    async fn refuses_a_moment_it_could_not_watch() {
        let env = Env::new();
        for moment in [
            json!({ "type": "daily", "time": "9h" }),
            json!({ "type": "daily", "time": "09:00", "days": [8] }),
            json!({ "type": "every", "minutes": 1 }),
            json!({ "type": "every", "minutes": 15, "from": "18:00", "to": "09:00" }),
        ] {
            let input = serde_json::from_value(json!({ "text": "x", "moments": [moment] })).expect("input");
            assert!(refusal(env.service.save_habit(None, input, None, false)).contains("moments"));
        }
        assert!(env.store.list_habits().expect("habits").is_empty());
    }

    #[tokio::test]
    async fn only_loads_a_script_that_went_through_a_trial() {
        let env = Env::new();
        let input = json!({ "text": "x", "moments": [{ "type": "every", "minutes": 15 }], "script": "import atlas" });
        let input = serde_json::from_value(input).expect("input");
        assert!(refusal(env.service.save_habit(None, input, None, false)).contains("try_habit_script"));
    }
}
