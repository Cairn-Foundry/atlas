// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Dates, durations and counts, written the way the language in service writes them.

use atlas_i18n::{Language, current, tr};
use chrono::{DateTime, Datelike, Local, NaiveDate, Utc};

const FRENCH_MONTHS: [&str; 12] = [
    "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc.",
];
const ENGLISH_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const FRENCH_DAYS: [&str; 7] = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"];
const ENGLISH_DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
/// French groups digits with a narrow space that never breaks.
const NARROW_SPACE: char = '\u{202f}';
/// Parts two facts written on one line.
pub const MIDDLE_DOT: char = '\u{b7}';

pub fn parse_date(iso: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|date| date.with_timezone(&Utc))
}

fn day_and_month(date: &impl Datelike) -> String {
    let month = date.month0() as usize;
    tr!("{} {}", "{1} {0}", date.day(), {
        match current() {
            Language::Fr => FRENCH_MONTHS[month],
            Language::En => ENGLISH_MONTHS[month],
        }
    })
}

/// When a message was sent, in local time: the time alone today, the day before it otherwise.
pub fn message_time(iso: &str, now: DateTime<Utc>) -> String {
    let Some(sent) = parse_date(iso).map(|date| date.with_timezone(&Local)) else {
        return String::new();
    };
    let time = sent.format("%H:%M");
    if sent.date_naive() == now.with_timezone(&Local).date_naive() {
        time.to_string()
    } else {
        format!("{} {time}", day_and_month(&sent))
    }
}

/// A moment to come within a week, in local time: its time alone today, with its day otherwise.
pub fn coming_time(iso: &str, now: DateTime<Utc>) -> String {
    let Some(date) = parse_date(iso).map(|date| date.with_timezone(&Local)) else {
        return String::new();
    };
    let time = date.format("%H:%M");
    if date.date_naive() == now.with_timezone(&Local).date_naive() {
        return tr!("à {time}", "at {time}");
    }
    let day = date.weekday().num_days_from_monday() as usize;
    let (french, english) = (FRENCH_DAYS[day], ENGLISH_DAYS[day]);
    tr!("{french} à {time}", "{english} at {time}")
}

fn long_day(date: &impl Datelike) -> String {
    tr!("{} {}", "{}, {}", day_and_month(date), date.year())
}

/// A date and its time, in local time; empty for an unreadable date.
pub fn date_time(iso: &str) -> String {
    parse_date(iso)
        .map(|date| date.with_timezone(&Local))
        .map(|date| format!("{}, {}", long_day(&date), date.format("%H:%M")))
        .unwrap_or_default()
}

/// A day of the usage report (`2026-11-03`); the key itself when it cannot be read.
pub fn usage_day(key: &str) -> String {
    NaiveDate::parse_from_str(key, "%Y-%m-%d").map_or_else(|_| key.to_owned(), |day| long_day(&day))
}

/// "6 min", "1 h 04".
pub fn duration(milliseconds: i64) -> String {
    let minutes = (milliseconds / 60_000).max(0);
    if minutes < 60 {
        return format!("{minutes} min");
    }
    format!("{} h {:02}", minutes / 60, minutes % 60)
}

/// The time elapsed since a date; empty when it cannot be read.
pub fn elapsed(iso: &str, now: DateTime<Utc>) -> String {
    parse_date(iso)
        .map(|from| duration((now - from).num_milliseconds()))
        .unwrap_or_default()
}

/// Elapsed thinking time, shown only after 5 s: "7 s", "1 min 04 s".
pub fn thinking_time(seconds: u64) -> Option<String> {
    match seconds {
        0..5 => None,
        5..60 => Some(format!("{seconds} s")),
        _ => Some(format!("{} min {:02} s", seconds / 60, seconds % 60)),
    }
}

/// Compact token count: "850", "850 k", "1,2 M" (a decimal point in English).
pub fn tokens(count: u64) -> String {
    if count < 1000 {
        return count.to_string();
    }
    if count < 999_500 {
        return format!("{} k", (count as f64 / 1000.0).round());
    }
    let tenths = (count as f64 / 100_000.0).round() as u64;
    let whole = grouped(tenths / 10);
    match tenths % 10 {
        0 => format!("{whole} M"),
        decimal => tr!("{whole},{decimal} M", "{whole}.{decimal} M"),
    }
}

/// A count written out in full, its digits grouped by three.
pub fn grouped(count: u64) -> String {
    let separator = match current() {
        Language::Fr => NARROW_SPACE,
        Language::En => ',',
    };
    let digits = count.to_string();
    let mut text = String::with_capacity(digits.len() * 2);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            text.push(separator);
        }
        text.push(digit);
    }
    text
}

/// The share of a bar in the largest one, from 0 to 1; what is not zero stays visible.
pub fn bar_share(value: u64, largest: u64) -> f32 {
    if value == 0 || largest == 0 {
        return 0.0;
    }
    (value as f32 / largest as f32).max(0.01)
}

#[cfg(test)]
mod tests {
    use atlas_i18n::scoped;

    use super::*;

    #[test]
    fn counts_tokens_the_way_the_language_writes_them() {
        let _french = scoped(Language::Fr);
        assert_eq!(tokens(999), "999");
        assert_eq!(tokens(850_400), "850 k");
        assert_eq!(tokens(999_499), "999 k");
        assert_eq!(tokens(999_500), "1 M");
        assert_eq!(tokens(1_234_000), "1,2 M");
        let _english = scoped(Language::En);
        assert_eq!(tokens(1_234_000), "1.2 M");
        assert_eq!(grouped(1_234_567), "1,234,567");
        assert_eq!(grouped(123), "123");
    }

    #[test]
    fn pads_the_minutes_past_the_hour_and_never_goes_under_zero() {
        assert_eq!(duration(-5_000), "0 min");
        assert_eq!(duration(59 * 60_000 + 59_999), "59 min");
        assert_eq!(duration(64 * 60_000), "1 h 04");
    }

    #[test]
    fn shows_the_day_only_when_it_is_not_today() {
        let _french = scoped(Language::Fr);
        let sent = Local::now();
        let iso = sent.to_rfc3339();
        assert_eq!(
            message_time(&iso, sent.with_timezone(&Utc)),
            sent.format("%H:%M").to_string()
        );
        let later = message_time(&iso, sent.with_timezone(&Utc) + chrono::Duration::days(2));
        assert!(later.starts_with(&sent.day().to_string()), "{later}");
        assert_eq!(message_time("yesterday", Utc::now()), "");
    }

    #[test]
    fn writes_a_day_of_the_report_in_each_language() {
        let _french = scoped(Language::Fr);
        assert_eq!(usage_day("2026-11-03"), "3 nov. 2026");
        let _english = scoped(Language::En);
        assert_eq!(usage_day("2026-11-03"), "Nov 3, 2026");
        assert_eq!(usage_day("unknown"), "unknown");
    }

    #[test]
    fn hides_a_short_thinking_time() {
        assert_eq!(thinking_time(4), None);
        assert_eq!(thinking_time(59).as_deref(), Some("59 s"));
        assert_eq!(thinking_time(64).as_deref(), Some("1 min 04 s"));
    }
}
