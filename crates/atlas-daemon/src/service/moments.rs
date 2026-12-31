// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! When a habit applies: what a moment may say, its next time on the clock of the master, and how he
//! reads it.

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone, Utc};

use crate::clock::{iso, parse_iso};
use crate::error::{Result, refuse};
use crate::language::tr;
use crate::store::{HabitContent, HabitEvent, HabitMoment, HabitWindow};

/// Shortest time between two runs of a habit that wakes a session each time.
const LEAST_MINUTES: u32 = 15;
/// The same for one a script checks, which costs no session.
const LEAST_SCRIPT_MINUTES: u32 = 5;
const MOST_MINUTES: u32 = 7 * 24 * 60;

fn parse_time(time: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(time, "%H:%M").ok()
}

fn parse_day(day: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()
}

fn are_days(days: &[u8]) -> bool {
    days.iter().all(|day| (1..=7).contains(day))
}

fn holds_day(days: &[u8], date: NaiveDate) -> bool {
    days.is_empty() || days.contains(&(date.weekday().number_from_monday() as u8))
}

impl HabitWindow {
    fn is_empty(&self) -> bool {
        self.from.is_none() && self.to.is_none() && self.days.is_empty()
    }

    /// Its first and last minutes on a day.
    fn hours(&self) -> (NaiveTime, NaiveTime) {
        let time = |time: &Option<String>| time.as_deref().and_then(parse_time);
        let last = NaiveTime::from_hms_opt(23, 59, 0).unwrap_or_default();
        (time(&self.from).unwrap_or_default(), time(&self.to).unwrap_or(last))
    }

    fn is_valid(&self) -> bool {
        let is_time = |time: &Option<String>| time.as_deref().is_none_or(|time| parse_time(time).is_some());
        let (from, to) = self.hours();
        is_time(&self.from) && is_time(&self.to) && from < to && are_days(&self.days)
    }

    /// The last minute counts whole: a check due at the very end of the window is still in it.
    fn is_open<Z: TimeZone>(&self, now: &DateTime<Z>) -> bool {
        let (from, to) = self.hours();
        let time = now.time();
        holds_day(&self.days, now.date_naive()) && from <= time && time - to < Duration::minutes(1)
    }
}

/// Refuses a moment Atlas could not watch.
pub(super) fn check_moments(content: &HabitContent) -> Result<()> {
    let least = if content.script.is_some() {
        LEAST_SCRIPT_MINUTES
    } else {
        LEAST_MINUTES
    };
    let is_valid = |moment: &HabitMoment| match moment {
        HabitMoment::Daily { time, days } => parse_time(time).is_some() && are_days(days),
        HabitMoment::Monthly { time, day } => parse_time(time).is_some() && (1..=31).contains(day),
        HabitMoment::Every { minutes, window } => (least..=MOST_MINUTES).contains(minutes) && window.is_valid(),
        HabitMoment::Date { at } => parse_iso(at).is_some(),
        HabitMoment::Event { window, .. } => window.is_valid(),
    };
    if !content.moments.iter().all(is_valid) {
        refuse!(
            "moments : heures en HH:MM, from avant to, jours de 1 à 7 ou de 1 à 31, minutes de {least} à {MOST_MINUTES}, date ISO avec son décalage",
            "moments: times as HH:MM, from before to, days from 1 to 7 or from 1 to 31, minutes from {least} to {MOST_MINUTES}, ISO date with its offset"
        );
    }
    let is_day = |day: &Option<String>| day.as_deref().is_none_or(|day| parse_day(day).is_some());
    if !is_day(&content.since) || !is_day(&content.until) {
        refuse!("since et until : AAAA-MM-JJ", "since and until: YYYY-MM-DD");
    }
    Ok(())
}

/// An hour of a day on the clock of the zone. The hour the clocks skip in spring does not exist: the
/// next one stands for it.
fn at<Z: TimeZone>(zone: &Z, date: NaiveDate, time: NaiveTime) -> Option<DateTime<Z>> {
    let wanted = date.and_time(time);
    zone.from_local_datetime(&wanted)
        .earliest()
        .or_else(|| zone.from_local_datetime(&(wanted + Duration::hours(1))).earliest())
}

/// The first day that `is_wanted`, at `time`, strictly after `after`.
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
            let moment = at(&zone, date, time)?;
            (moment > *after).then(|| moment.with_timezone(&Utc))
        })
}

fn is_day_of_month(date: NaiveDate, day: u8) -> bool {
    let is_last = date.succ_opt().is_none_or(|next| next.month() != date.month());
    date.day() == u32::from(day) || (is_last && u32::from(day) > date.day())
}

/// The next check of a habit that repeats in a window: counted from its first minute of each day, so
/// the checks fall on the hours the master gave.
fn next_in_window<Z: TimeZone>(after: &DateTime<Z>, minutes: u32, window: &HabitWindow) -> Option<DateTime<Utc>> {
    let (from, to) = window.hours();
    let zone = after.timezone();
    let days = after.date_naive().iter_days().take(8);
    days.filter(|date| holds_day(&window.days, *date)).find_map(|date| {
        let (first, last) = (at(&zone, date, from)?, at(&zone, date, to)?);
        if first > *after {
            return Some(first.with_timezone(&Utc));
        }
        let minutes = i64::from(minutes);
        let checks = (after.clone() - first.clone()).num_minutes() / minutes + 1;
        let next = first + Duration::minutes(checks * minutes);
        (next <= last).then(|| next.with_timezone(&Utc))
    })
}

/// The next time of a moment strictly after `after`; none for a past date, and for an event.
fn next_time<Z: TimeZone>(moment: &HabitMoment, after: &DateTime<Z>) -> Option<DateTime<Utc>> {
    match moment {
        HabitMoment::Daily { time, days } => next_day(after, time, |date| holds_day(days, date)),
        HabitMoment::Monthly { time, day } => next_day(after, time, |date| is_day_of_month(date, *day)),
        HabitMoment::Every { minutes, window } if window.is_empty() => {
            Some(after.with_timezone(&Utc) + Duration::minutes(i64::from(*minutes)))
        }
        HabitMoment::Every { minutes, window } => next_in_window(after, *minutes, window),
        HabitMoment::Date { at } => parse_iso(at).filter(|at| *at > after.with_timezone(&Utc)),
        HabitMoment::Event { .. } => None,
    }
}

/// Whether a day is one of those the habit lasts.
fn lasts_on(content: &HabitContent, day: NaiveDate) -> bool {
    let bound = |day: &Option<String>| day.as_deref().and_then(parse_day);
    bound(&content.since).is_none_or(|since| since <= day) && bound(&content.until).is_none_or(|until| day <= until)
}

fn next_after<Z: TimeZone>(content: &HabitContent, after: &DateTime<Z>) -> Option<DateTime<Utc>> {
    let zone = after.timezone();
    let since = content.since.as_deref().and_then(parse_day);
    // The first minute of its first day counts.
    let since = since
        .and_then(|since| at(&zone, since, NaiveTime::default()))
        .map(|since| since - Duration::seconds(1));
    let after = since.filter(|since| since > after).unwrap_or_else(|| after.clone());
    let moments = content.moments.iter();
    let next = moments.filter_map(|moment| next_time(moment, &after)).min()?;
    lasts_on(content, next.with_timezone(&zone).date_naive()).then_some(next)
}

pub(super) fn next_of(content: &HabitContent, after: DateTime<Utc>) -> Option<String> {
    next_after(content, &after.with_timezone(&Local)).map(iso)
}

/// Whether the habit still waits for an event, now or later.
pub(super) fn awaits_event(content: &HabitContent, now: DateTime<Utc>) -> bool {
    let today = now.with_timezone(&Local).date_naive();
    let is_over = content
        .until
        .as_deref()
        .and_then(parse_day)
        .is_some_and(|until| until < today);
    let mut moments = content.moments.iter();
    !is_over && moments.any(|moment| matches!(moment, HabitMoment::Event { .. }))
}

/// Whether what happened may be told now: an event outside the hours of the habit waits for them.
pub(super) fn is_event_time(content: &HabitContent, now: DateTime<Utc>) -> bool {
    let now = now.with_timezone(&Local);
    let mut moments = content.moments.iter();
    lasts_on(content, now.date_naive())
        && moments.any(|moment| matches!(moment, HabitMoment::Event { window, .. } if window.is_open(&now)))
}

/// Whether a moment long past is worth catching up. A regular check is not once its hours are over:
/// the next one looks at the same things.
pub(super) fn is_worth_catching_up(content: &HabitContent, missed: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    let (just_before, now) = (
        (missed - Duration::seconds(1)).with_timezone(&Local),
        now.with_timezone(&Local),
    );
    content.moments.iter().any(|moment| match moment {
        HabitMoment::Every { window, .. } => window.is_open(&now) && lasts_on(content, now.date_naive()),
        HabitMoment::Event { .. } => false,
        moment => next_time(moment, &just_before).is_some_and(|time| time <= now),
    })
}

/// Whether nothing to say is what the master expects: the habit watches for something. One that comes
/// at its hour is waited for, and its silence would look like a failure.
pub(super) fn is_watching(content: &HabitContent) -> bool {
    let is_watch = |moment: &HabitMoment| matches!(moment, HabitMoment::Every { .. } | HabitMoment::Event { .. });
    content.script.is_some() || content.condition.is_some() || content.moments.iter().all(is_watch)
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

/// The days of a week in words, none for all of them.
fn days_label(days: &[u8]) -> Option<String> {
    let mut days = days.to_vec();
    days.sort_unstable();
    days.dedup();
    match days.as_slice() {
        [] | [1, 2, 3, 4, 5, 6, 7] => None,
        [1, 2, 3, 4, 5] => Some(tr!("du lundi au vendredi", "from Monday to Friday")),
        days => Some(days.iter().map(|day| day_name(*day)).collect::<Vec<_>>().join(", ")),
    }
}

/// What a window adds to a moment, with the space or the comma before it.
fn window_label(window: &HabitWindow) -> String {
    let (from, to) = (
        window.from.as_deref().map(time_label),
        window.to.as_deref().map(time_label),
    );
    let hours = match (from, to) {
        (Some(from), Some(to)) => tr!(" entre {from} et {to}", " between {from} and {to}"),
        (Some(from), None) => tr!(" à partir de {from}", " from {from} on"),
        (None, Some(to)) => tr!(" jusqu'à {to}", " until {to}"),
        (None, None) => String::new(),
    };
    let days = days_label(&window.days).map_or_else(String::new, |days| format!(", {days}"));
    format!("{hours}{days}")
}

fn moment_label(moment: &HabitMoment) -> String {
    match moment {
        HabitMoment::Daily { time, days } => {
            let time = time_label(time);
            match days_label(days) {
                None => tr!("chaque jour à {time}", "every day at {time}"),
                Some(days) => tr!("{days} à {time}", "{days} at {time}"),
            }
        }
        HabitMoment::Monthly { time, day } => {
            let time = time_label(time);
            tr!(
                "le {day} de chaque mois à {time}",
                "on day {day} of each month at {time}"
            )
        }
        HabitMoment::Every { minutes, window } => {
            let window = window_label(window);
            if minutes % 60 == 0 {
                let hours = minutes / 60;
                tr!("toutes les {hours} h{window}", "every {hours} h{window}")
            } else {
                tr!("toutes les {minutes} min{window}", "every {minutes} min{window}")
            }
        }
        HabitMoment::Date { at } => match parse_iso(at) {
            Some(at) => {
                let at = at.with_timezone(&Local);
                let time = hour_label(at.time());
                tr!("le {} à {time}", "on {} at {time}", at.format("%d/%m/%Y"))
            }
            None => at.clone(),
        },
        HabitMoment::Event { event, window } => {
            let event = match event {
                HabitEvent::PipelineFailed => tr!("dès qu'une pipeline échoue", "as soon as a pipeline fails"),
                HabitEvent::Merged => tr!("dès qu'une MR est mergée", "as soon as an MR is merged"),
                HabitEvent::Commented => {
                    tr!("dès qu'une MR reçoit un commentaire", "as soon as an MR gets a comment")
                }
                HabitEvent::Opened => tr!("dès qu'un agent ouvre une MR", "as soon as an agent opens an MR"),
                HabitEvent::Finished => tr!(
                    "dès qu'un agent rend un travail sans MR",
                    "as soon as an agent hands over work without an MR"
                ),
            };
            format!("{event}{}", window_label(window))
        }
    }
}

/// When a habit applies, written from what Atlas really watches.
pub(super) fn when_label(content: &HabitContent) -> Option<String> {
    if content.moments.is_empty() {
        return None;
    }
    let mut label = content.moments.iter().map(moment_label).collect::<Vec<_>>().join(" ; ");
    let day = |day: &Option<String>| Some(parse_day(day.as_deref()?)?.format("%d/%m/%Y").to_string());
    if let Some(since) = day(&content.since) {
        label.push_str(&tr!(", à partir du {since}", ", from {since} on"));
    }
    if let Some(until) = day(&content.until) {
        label.push_str(&tr!(", jusqu'au {until}", ", until {until}"));
    }
    if let Some(condition) = &content.condition {
        label.push_str(&format!(", {condition}"));
    }
    let mut letters = label.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
}

#[cfg(test)]
mod tests {
    use chrono::FixedOffset;
    use serde_json::{Value, json};

    use super::*;
    use crate::contract::HabitState;

    fn date(at: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(at).expect("date")
    }

    fn moment(moment: Value) -> HabitMoment {
        serde_json::from_value(moment).expect("moment")
    }

    fn next(wanted: Value, after: &str) -> Option<String> {
        next_time(&moment(wanted), &date(after)).map(iso)
    }

    fn content(moments: Vec<Value>) -> HabitContent {
        HabitContent {
            moments: moments.into_iter().map(moment).collect(),
            ..HabitContent::new("x".to_owned(), HabitState::On)
        }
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
    fn repeats_only_in_the_hours_and_on_the_days_given() {
        let checks = json!({ "type": "every", "minutes": 15, "from": "10:00", "to": "16:30", "days": [1, 2, 3, 4, 5] });
        let next = |after: &str| next(checks.clone(), after).expect("a next time");
        assert_eq!(next("2026-01-01T07:12:00+00:00"), "2026-01-01T10:00:00.000Z");
        assert_eq!(next("2026-01-01T10:00:20+00:00"), "2026-01-01T10:15:00.000Z");
        assert_eq!(next("2026-01-01T16:20:00+00:00"), "2026-01-01T16:30:00.000Z");
        // Friday evening goes on with Monday.
        assert_eq!(next("2026-01-02T16:30:00+00:00"), "2026-01-05T10:00:00.000Z");
    }

    #[test]
    fn lasts_from_its_first_day_to_its_last() {
        let bounded = HabitContent {
            since: Some("2026-01-10".to_owned()),
            until: Some("2026-01-11".to_owned()),
            ..content(vec![json!({ "type": "daily", "time": "00:00" })])
        };
        let next = |after: &str| next_after(&bounded, &date(after)).map(iso);
        assert_eq!(
            next("2026-01-01T09:00:00+00:00").as_deref(),
            Some("2026-01-10T00:00:00.000Z")
        );
        assert_eq!(
            next("2026-01-10T00:00:00+00:00").as_deref(),
            Some("2026-01-11T00:00:00.000Z")
        );
        assert_eq!(next("2026-01-11T00:00:00+00:00"), None);
    }

    #[test]
    fn opens_a_window_until_the_end_of_its_last_minute() {
        let window = |from: &str, to: Option<&str>| HabitWindow {
            from: Some(from.to_owned()),
            to: to.map(str::to_owned),
            days: vec![4],
        };
        let day = window("10:00", Some("16:30"));
        assert!(day.is_open(&date("2026-01-01T16:30:20+00:00")));
        assert!(!day.is_open(&date("2026-01-01T16:31:00+00:00")));
        assert!(!day.is_open(&date("2026-01-02T12:00:00+00:00")));
        assert!(window("10:00", None).is_open(&date("2026-01-01T23:59:30+00:00")));
    }

    #[test]
    fn says_what_it_watches_in_the_words_of_the_master() {
        let label = |wanted: Value| moment_label(&moment(wanted));
        assert_eq!(label(json!({ "type": "daily", "time": "09:00" })), "chaque jour à 9 h");
        assert_eq!(
            label(json!({ "type": "daily", "time": "17:30", "days": [5] })),
            "vendredi à 17 h 30"
        );
        assert_eq!(label(json!({ "type": "every", "minutes": 120 })), "toutes les 2 h");
        assert_eq!(
            label(json!({ "type": "every", "minutes": 15, "from": "10:00", "to": "16:30", "days": [1, 2, 3, 4, 5] })),
            "toutes les 15 min entre 10 h et 16 h 30, du lundi au vendredi"
        );
        assert_eq!(
            label(json!({ "type": "event", "event": "pipeline-failed", "from": "09:00" })),
            "dès qu'une pipeline échoue à partir de 9 h"
        );
    }
}
