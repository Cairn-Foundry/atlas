// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The habits: what the master wants Atlas to do by itself, the moments it watches for them, and
//! the ones whose moment came. A habit gives no permission: its run asks like any other.

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::Deserialize;

use crate::clock::{iso, parse_iso};
use crate::contract::{
    HabitState, HabitView, MergeRequestState, MessageAction, MessageKind, PipelineState, UndoTarget,
};
use crate::error::{Result, refuse};
use crate::language::tr;
use crate::store::{
    AgentRecord, HabitContent, HabitEvent, HabitMoment, HabitRecord, MergeRequestRecord, MessageExtras,
};

use super::{AgentService, Event, Wakeup};

const TEXT_MAX_CHARS: usize = 1000;
/// Shortest time between two runs of a habit that repeats.
const LEAST_MINUTES: u32 = 15;
const MOST_MINUTES: u32 = 7 * 24 * 60;
/// Past it, a moment was missed: the machine was off or asleep, and the master is told so.
const LATE_AFTER: Duration = Duration::minutes(30);

/// A habit as a session writes it: a field left out keeps its value.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HabitInput {
    pub text: Option<String>,
    pub moments: Option<Vec<HabitMoment>>,
    pub action: Option<String>,
    pub condition: Option<String>,
    pub exception: Option<String>,
    pub project: Option<String>,
    /// Why Atlas cannot follow it.
    pub problem: Option<String>,
    pub is_on: Option<bool>,
}

/// A habit whose moment came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueHabit {
    pub content: HabitContent,
    pub project: Option<String>,
    /// When it should have been done, once that is long past.
    pub missed_at: Option<String>,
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

fn parse_time(time: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(time, "%H:%M").ok()
}

fn check_moment(moment: &HabitMoment) -> Result<()> {
    let is_valid = match moment {
        HabitMoment::Daily { time, days } => parse_time(time).is_some() && days.iter().all(|day| (1..=7).contains(day)),
        HabitMoment::Monthly { time, day } => parse_time(time).is_some() && (1..=31).contains(day),
        HabitMoment::Every { minutes } => (LEAST_MINUTES..=MOST_MINUTES).contains(minutes),
        HabitMoment::Date { at } => parse_iso(at).is_some(),
        HabitMoment::Event { .. } => true,
    };
    if !is_valid {
        refuse!(
            "moments : heure en HH:MM, jours de 1 à 7 ou de 1 à 31, minutes de {LEAST_MINUTES} à {MOST_MINUTES}, date ISO avec son décalage",
            "moments: time as HH:MM, days from 1 to 7 or from 1 to 31, minutes from {LEAST_MINUTES} to {MOST_MINUTES}, ISO date with its offset"
        );
    }
    Ok(())
}

/// The first day from `start` on that `is_wanted`, at `time`, strictly after `after`.
fn next_day<Z: TimeZone>(
    after: &DateTime<Z>,
    time: &str,
    is_wanted: impl Fn(NaiveDate) -> bool,
) -> Option<DateTime<Utc>> {
    let time = parse_time(time)?;
    let zone = after.timezone();
    after
        .date_naive()
        .iter_days()
        // Two months hold every day of a month at least once.
        .take(63)
        .filter(|date| is_wanted(*date))
        .find_map(|date| {
            let wanted = date.and_time(time);
            // The hour the clocks skip in spring does not exist: the next one stands for it.
            let moment = zone
                .from_local_datetime(&wanted)
                .earliest()
                .or_else(|| zone.from_local_datetime(&(wanted + Duration::hours(1))).earliest())?;
            (moment > *after).then(|| moment.with_timezone(&Utc))
        })
}

fn is_day_of_month(date: NaiveDate, day: u8) -> bool {
    let is_last = date.succ_opt().is_none_or(|next| next.month() != date.month());
    date.day() == u32::from(day) || (is_last && u32::from(day) > date.day())
}

/// The next time of a moment strictly after `after`; none for a past date, and for an event.
fn next_time<Z: TimeZone>(moment: &HabitMoment, after: &DateTime<Z>) -> Option<DateTime<Utc>> {
    match moment {
        HabitMoment::Daily { time, days } => next_day(after, time, |date| {
            days.is_empty() || days.contains(&(date.weekday().number_from_monday() as u8))
        }),
        HabitMoment::Monthly { time, day } => next_day(after, time, |date| is_day_of_month(date, *day)),
        HabitMoment::Every { minutes } => Some(after.with_timezone(&Utc) + Duration::minutes(i64::from(*minutes))),
        HabitMoment::Date { at } => parse_iso(at).filter(|at| *at > after.with_timezone(&Utc)),
        HabitMoment::Event { .. } => None,
    }
}

fn next_of(moments: &[HabitMoment], after: DateTime<Utc>) -> Option<String> {
    let after = after.with_timezone(&Local);
    moments
        .iter()
        .filter_map(|moment| next_time(moment, &after))
        .min()
        .map(iso)
}

/// An hour as the master reads it: 9 h, 9 h 30, or 09:30 in English.
fn hour_label(time: NaiveTime) -> String {
    let english = time.format("%H:%M");
    let french = match time.format("%M").to_string().as_str() {
        "00" => time.format("%-H h").to_string(),
        _ => time.format("%-H h %M").to_string(),
    };
    tr!("{french}", "{english}")
}

fn time_label(time: &str) -> String {
    parse_time(time).map_or_else(|| time.to_owned(), hour_label)
}

fn day_name(day: u8) -> String {
    match day {
        1 => tr!("lundi", "Monday"),
        2 => tr!("mardi", "Tuesday"),
        3 => tr!("mercredi", "Wednesday"),
        4 => tr!("jeudi", "Thursday"),
        5 => tr!("vendredi", "Friday"),
        6 => tr!("samedi", "Saturday"),
        _ => tr!("dimanche", "Sunday"),
    }
}

fn moment_label(moment: &HabitMoment) -> String {
    match moment {
        HabitMoment::Daily { time, days } => {
            let time = time_label(time);
            let mut days = days.clone();
            days.sort_unstable();
            days.dedup();
            match days.as_slice() {
                [] | [1, 2, 3, 4, 5, 6, 7] => tr!("chaque jour à {time}", "every day at {time}"),
                [1, 2, 3, 4, 5] => tr!("du lundi au vendredi à {time}", "from Monday to Friday at {time}"),
                days => {
                    let names = days.iter().map(|day| day_name(*day)).collect::<Vec<_>>().join(", ");
                    tr!("{names} à {time}", "{names} at {time}")
                }
            }
        }
        HabitMoment::Monthly { time, day } => {
            let time = time_label(time);
            tr!(
                "le {day} de chaque mois à {time}",
                "on day {day} of each month at {time}"
            )
        }
        HabitMoment::Every { minutes } if minutes % 60 == 0 => {
            let hours = minutes / 60;
            tr!("toutes les {hours} h", "every {hours} h")
        }
        HabitMoment::Every { minutes } => tr!("toutes les {minutes} min", "every {minutes} min"),
        HabitMoment::Date { at } => match parse_iso(at) {
            Some(at) => {
                let at = at.with_timezone(&Local);
                let time = hour_label(at.time());
                tr!("le {} à {time}", "on {} at {time}", at.format("%d/%m/%Y"))
            }
            None => at.clone(),
        },
        HabitMoment::Event { event } => match event {
            HabitEvent::PipelineFailed => tr!("dès qu'une pipeline échoue", "as soon as a pipeline fails"),
            HabitEvent::Merged => tr!("dès qu'une MR est mergée", "as soon as an MR is merged"),
            HabitEvent::Commented => tr!("dès qu'une MR reçoit un commentaire", "as soon as an MR gets a comment"),
        },
    }
}

fn when_label(content: &HabitContent) -> Option<String> {
    if content.moments.is_empty() {
        return None;
    }
    let mut label = content.moments.iter().map(moment_label).collect::<Vec<_>>().join(" ; ");
    if let Some(condition) = &content.condition {
        label.push_str(&format!(", {condition}"));
    }
    let mut letters = label.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
}

impl AgentService {
    fn habit_view(&self, habit: HabitRecord) -> Result<HabitView> {
        let when = when_label(&habit.content);
        let project = self.habit_project(&habit.content)?;
        let content = habit.content;
        Ok(HabitView {
            id: habit.id,
            text: content.text,
            state: content.state,
            when,
            action: content.action,
            exception: content.exception,
            project,
            problem: content.problem,
            next_at: content.next_at.filter(|_| content.state == HabitState::On),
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

    /// The master writes a habit in his words; the main session works out when it applies.
    pub fn write_habit(&self, words: &str) -> Result<HabitView> {
        let habit = self.store().add_habit(HabitContent {
            text: clean_text(words)?,
            state: HabitState::Reading,
            moments: Vec::new(),
            action: None,
            condition: None,
            exception: None,
            repo_path: None,
            problem: None,
            next_at: None,
            occurrences: Vec::new(),
        })?;
        self.emit(Event::Habits);
        self.send_habit(&habit.id);
        self.habit_view(habit)
    }

    /// The master changes the words of a habit, or turns it on or off.
    pub fn change_habit(&self, id: &str, text: Option<&str>, is_on: Option<bool>) -> Result<()> {
        let mut habit = self.store().require_habit(id)?;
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
        content.next_at = next_of(&content.moments, self.now());
        let has_event = content
            .moments
            .iter()
            .any(|moment| matches!(moment, HabitMoment::Event { .. }));
        if content.next_at.is_none() && !has_event {
            refuse!(
                "cette habitude n'a plus aucun moment à venir : changez ses mots",
                "this habit has no moment left to come: change its words"
            );
        }
        content.state = HabitState::On;
        content.problem = None;
        Ok(())
    }

    pub fn remove_habit(&self, id: &str) -> Result<()> {
        self.store().require_habit(id)?;
        self.store().delete_habit(id)?;
        self.emit(Event::Habits);
        Ok(())
    }

    /// A session of the orchestrator writes a habit, or what it understood of the one it names. In
    /// a conversation, the master is shown what Atlas will do, with an undo for a new one.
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
                content: HabitContent {
                    text: clean_text(input.text.as_deref().unwrap_or_default())?,
                    state: HabitState::On,
                    moments: Vec::new(),
                    action: None,
                    condition: None,
                    exception: None,
                    repo_path: None,
                    problem: None,
                    next_at: None,
                    occurrences: Vec::new(),
                },
            },
        };
        let content = &mut habit.content;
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
        if let Some(moments) = input.moments {
            moments.iter().try_for_each(check_moment)?;
            content.moments = moments;
        }
        content.action = changed(input.action, content.action.take());
        content.condition = changed(input.condition, content.condition.take());
        content.exception = changed(input.exception, content.exception.take());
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
            kind: Some(MessageKind::Notice),
            actions,
            channel_id: thread.map(str::to_owned),
            ..MessageExtras::default()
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

    /// Closes the reading of a habit that ended without a moment to watch.
    pub fn close_habit_reading(&self, id: &str) -> Result<()> {
        let Some(mut habit) = self
            .store()
            .get_habit(id)?
            .filter(|habit| habit.content.state == HabitState::Reading)
        else {
            return Ok(());
        };
        habit.content.state = HabitState::Unclear;
        habit.content.problem = Some(tr!(
            "Je n'ai pas su dire quand l'appliquer. Précisez le moment ou l'événement.",
            "I could not tell when to apply it. Give the moment or the event."
        ));
        self.store().save_habit(&habit)?;
        self.emit(Event::Habits);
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
        let mut events = Vec::new();
        if after.pipeline == Some(PipelineState::Failed) && before.pipeline != after.pipeline {
            events.push((HabitEvent::PipelineFailed, "the pipeline failed on"));
        }
        if after.state == Some(MergeRequestState::Merged) && before.state != after.state {
            events.push((HabitEvent::Merged, "merged:"));
        }
        if last_note(after) > last_note(before) {
            events.push((HabitEvent::Commented, "new comment on"));
        }
        if events.is_empty() {
            return Ok(());
        }
        for mut habit in self.store().list_habits()? {
            let content = &mut habit.content;
            let is_concerned = content.state == HabitState::On
                && content.repo_path.as_ref().is_none_or(|path| *path == agent.repo_path);
            if !is_concerned {
                continue;
            }
            let count = content.occurrences.len();
            for (event, words) in &events {
                if content.moments.contains(&HabitMoment::Event { event: *event }) {
                    content.occurrences.push(format!(
                        "{words} {} ({}, {}), agentId {}",
                        after.url, agent.ticket_ref, agent.title, agent.id
                    ));
                }
            }
            if content.occurrences.len() > count {
                self.store().save_habit(&habit)?;
            }
        }
        Ok(())
    }

    /// The habits whose moment came, all together: the master hears of them in one message. Each
    /// moves on to its next time, so several missed times count for one.
    pub fn take_due_habits(&self) -> Result<Vec<DueHabit>> {
        // Left due, so they are caught up in one go once Atlas may act by itself again.
        if !self.has_quota()? {
            return Ok(Vec::new());
        }
        let now = self.now();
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
            if time.is_none() && content.occurrences.is_empty() {
                continue;
            }
            due.push(DueHabit {
                content: content.clone(),
                project: self.habit_project(content)?,
                missed_at: time.filter(|time| now - *time > LATE_AFTER).map(iso),
            });
            content.occurrences.clear();
            if time.is_some() {
                content.next_at = next_of(&content.moments, now);
            }
            let is_over = content.next_at.is_none()
                && !content
                    .moments
                    .iter()
                    .any(|moment| matches!(moment, HabitMoment::Event { .. }));
            if is_over {
                content.state = HabitState::Off;
            }
            self.store().save_habit(&habit)?;
        }
        if !due.is_empty() {
            self.emit(Event::Habits);
        }
        Ok(due)
    }
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;
    use serde_json::{Value, json};

    use super::*;
    use crate::testing::{Env, reading, refusal};

    const MR: &str = "https://gitlab.com/team/shop/-/merge_requests/7";

    fn save(env: &Env, input: Value) -> String {
        env.service
            .save_habit(None, serde_json::from_value(input).expect("input"), None, false)
            .expect("habit");
        env.store.list_habits().expect("habits").pop().expect("habit").id
    }

    fn state(env: &Env, id: &str) -> HabitState {
        env.store.require_habit(id).expect("habit").content.state
    }

    fn next(moment: Value, after: &str) -> Option<String> {
        let moment: HabitMoment = serde_json::from_value(moment).expect("moment");
        let after: DateTime<FixedOffset> = DateTime::parse_from_rfc3339(after).expect("date");
        next_time(&moment, &after).map(iso)
    }

    #[test]
    fn finds_the_next_time_in_the_hours_of_the_master() {
        let morning = json!({ "type": "daily", "time": "09:00" });
        // Thursday January 1st 2026, two hours ahead of UTC.
        assert_eq!(
            next(morning.clone(), "2026-01-01T08:59:00+02:00").as_deref(),
            Some("2026-01-01T07:00:00.000Z")
        );
        assert_eq!(
            next(morning, "2026-01-01T09:00:00+02:00").as_deref(),
            Some("2026-01-02T07:00:00.000Z")
        );
        assert_eq!(
            next(
                json!({ "type": "daily", "time": "17:00", "days": [1, 4] }),
                "2026-01-01T17:00:00+00:00"
            )
            .as_deref(),
            Some("2026-01-05T17:00:00.000Z")
        );
        assert_eq!(
            next(
                json!({ "type": "monthly", "time": "09:00", "day": 31 }),
                "2026-01-31T10:00:00+00:00"
            )
            .as_deref(),
            Some("2026-02-28T09:00:00.000Z")
        );
        assert_eq!(
            next(
                json!({ "type": "date", "at": "2026-01-01T08:00:00Z" }),
                "2026-01-01T09:00:00+00:00"
            ),
            None
        );
    }

    #[test]
    fn says_what_it_watches_in_the_words_of_the_master() {
        let label = |moment: Value| moment_label(&serde_json::from_value(moment).expect("moment"));
        assert_eq!(label(json!({ "type": "daily", "time": "09:00" })), "chaque jour à 9 h");
        assert_eq!(
            label(json!({ "type": "daily", "time": "17:30", "days": [5] })),
            "vendredi à 17 h 30"
        );
        assert_eq!(label(json!({ "type": "every", "minutes": 120 })), "toutes les 2 h");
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
            title: None,
            state: Some(MergeRequestState::Open),
            pipeline: Some(pipeline),
            head_sha: None,
            threads: reading().threads,
            failed_jobs: Vec::new(),
            answers: std::collections::BTreeMap::new(),
            checked_at: Some("2026-01-01T10:00:00.000Z".to_owned()),
            read_error: None,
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
    async fn asks_the_master_to_clarify_a_habit_nobody_could_read() {
        let env = Env::new();
        let mut wakeups = env.wakeups();
        let habit = env.service.write_habit("Fais au mieux").expect("habit");
        assert_eq!(habit.state, HabitState::Reading);
        let to_read = Wakeup::Habit(habit.id.clone());
        assert_eq!(wakeups.try_recv().expect("to read"), to_read);
        env.service.close_habit_reading(&habit.id).expect("closed");
        assert_eq!(state(&env, &habit.id), HabitState::Unclear);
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
        ] {
            let input = serde_json::from_value(json!({ "text": "x", "moments": [moment] })).expect("input");
            assert!(refusal(env.service.save_habit(None, input, None, false)).contains("moments"));
        }
        assert!(env.store.list_habits().expect("habits").is_empty());
    }
}
