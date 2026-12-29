// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The usage limits of the Claude subscription: what the sessions tell of them, what Atlas keeps for
//! the master, and the agents that wait for a reset.

use atlas_link::settings::{QUOTA_FIVE_HOUR, QUOTA_WEEK_MAX, QUOTA_WEEK_START, RESUME};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::claude::claude_env;
use crate::contract::{AgentStatus, QuotaView, QuotaWindow};
use crate::error::Result;
use crate::language::tr;
use crate::store::MessageExtras;
use crate::tools::run_tool;

use super::{AgentService, Event};

const QUOTA_KEY: &str = "quota.reading";
const WEEK_DAYS: i64 = 7;
/// Days of a week over which the limit does not move.
const STEADY_DAYS: i64 = 3;
const DAILY_RISE: u32 = 10;
/// Two resets this close are the same window, told by two sessions.
const SAME_WINDOW: Duration = Duration::minutes(30);
/// From there, a refusal for the rate is the limit of the subscription, not a passing one.
const NEARLY_SPENT: f64 = 95.0;
/// Left to a session that carries on by itself once the limit is over.
const RESUME_DELAY: Duration = Duration::minutes(2);
/// `/usage` is answered by Claude Code itself: no model reads it, and no token is spent. Without the
/// hooks, the servers nor the history of the master.
const ASK_USAGE: [&str; 7] = [
    "-p",
    "--tools",
    "",
    "--strict-mcp-config",
    "--setting-sources",
    "",
    "--no-session-persistence",
];
const USAGE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const CARRY_ON: &str = "The usage limit that stopped you is over. Carry on with your step where you left it.";

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Window {
    used: f64,
    #[serde(with = "seconds")]
    resets_at: DateTime<Utc>,
}

/// A date kept as Claude Code writes it, in seconds.
mod seconds {
    use chrono::{DateTime, Utc};
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(date: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i64(date.timestamp())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<DateTime<Utc>, D::Error> {
        DateTime::from_timestamp(i64::deserialize(deserializer)?, 0).ok_or_else(|| D::Error::custom("not a date"))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
struct Reading {
    five_hour: Option<Window>,
    week: Option<Window>,
}

/// One window of what Claude Code hands its status line.
fn read_window(limits: &Value, name: &str) -> Option<Window> {
    let window = limits.get(name)?;
    let resets_at = window.get("resets_at")?.as_f64()?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "a date in seconds, far below the precision of an f64"
    )]
    let resets_at = DateTime::from_timestamp(resets_at as i64, 0)?;
    let used = window
        .get("used_percentage")?
        .as_f64()
        .filter(|used| used.is_finite())?;
    Some(Window {
        used: used.clamp(0.0, 100.0),
        resets_at,
    })
}

/// `Dec 29 at 12:40pm`, `Jan 5, 2027 at 12pm` or `12:40pm`, in the time of the machine.
fn read_reset<Z: TimeZone>(text: &str, now: &DateTime<Z>) -> Option<DateTime<Utc>> {
    let (day, time) = match text.split_once(" at ") {
        Some((day, time)) => (Some(day), time),
        None => (None, text),
    };
    let (hour, half) = time.split_at_checked(time.len().checked_sub(2)?)?;
    let minutes = if hour.contains(':') { "" } else { ":00" };
    let time = NaiveTime::parse_from_str(&format!("{hour}{minutes}{half}"), "%I:%M%p").ok()?;
    let today = now.date_naive();
    let date = |text: &str| NaiveDate::parse_from_str(text, "%b %d, %Y").ok();
    let day = match day {
        Some(day) => date(day).or_else(|| {
            let of = |year: i32| date(&format!("{day}, {year}"));
            of(today.year())
                .filter(|day| *day >= today)
                .or_else(|| of(today.year() + 1))
        })?,
        None if time < now.time() => today.succ_opt()?,
        None => today,
    };
    let reset = now.timezone().from_local_datetime(&day.and_time(time)).earliest()?;
    Some(reset.with_timezone(&Utc))
}

/// The windows `/usage` tells in words; one that does not run has no reset, and is left out.
fn read_usage<Z: TimeZone>(text: &str, now: &DateTime<Z>) -> Reading {
    let window = |name: &str| {
        let line = text.lines().find_map(|line| line.trim().strip_prefix(name))?;
        let (used, rest) = line.split_once("% used")?;
        let reset = rest.split_once("resets ")?.1;
        let reset = reset.split_once(" (").map_or(reset, |(reset, _)| reset);
        Some(Window {
            used: used
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|used| used.is_finite())?
                .clamp(0.0, 100.0),
            resets_at: read_reset(reset.trim(), now)?,
        })
    };
    Reading {
        five_hour: window("Current session:"),
        week: window("Current week (all models):"),
    }
}

/// A session tells what its own last answer said, so an idle one is late: within a window what is
/// used only grows, and a window that ends sooner is an older one.
fn latest(held: Option<Window>, told: Option<Window>) -> Option<Window> {
    match (held, told) {
        (Some(held), Some(told)) if (held.resets_at - told.resets_at).abs() <= SAME_WINDOW => {
            Some(if told.used > held.used { told } else { held })
        }
        (Some(held), Some(told)) if told.resets_at < held.resets_at => Some(held),
        (held, told) => told.or(held),
    }
}

/// Atlas keeps more for the master early in the week, when what is left must last.
fn week_limit(start: u32, most: u32, resets_at: DateTime<Utc>, now: DateTime<Utc>) -> u32 {
    let elapsed_days = (WEEK_DAYS - (resets_at - now).num_days() - 1).clamp(0, WEEK_DAYS - 1);
    let raised_days = u32::try_from(elapsed_days + 1 - STEADY_DAYS).unwrap_or(0);
    (start + raised_days * DAILY_RISE).min(most)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "clamped to a percentage when it was read"
)]
fn percent(used: f64) -> u32 {
    used.round() as u32
}

impl AgentService {
    /// What is known of the windows that still run: one that was reset is unknown until told again.
    fn quota_reading(&self) -> Result<Reading> {
        let held: Reading = self
            .store()
            .get_value(QUOTA_KEY)?
            .and_then(|held| serde_json::from_str(&held).ok())
            .unwrap_or_default();
        let now = self.now();
        let running = |window: Option<Window>| window.filter(|window| window.resets_at > now);
        Ok(Reading {
            five_hour: running(held.five_hour),
            week: running(held.week),
        })
    }

    pub fn quota_view(&self) -> Result<QuotaView> {
        let reading = self.quota_reading()?;
        let view = |window: Window, limit_percent: u32| QuotaWindow {
            used_percent: percent(window.used),
            limit_percent,
            resets_at: crate::clock::iso(window.resets_at),
        };
        let five_hour_limit = self.number_setting(QUOTA_FIVE_HOUR)?;
        let (start, most) = (
            self.number_setting(QUOTA_WEEK_START)?,
            self.number_setting(QUOTA_WEEK_MAX)?,
        );
        Ok(QuotaView {
            five_hour: reading.five_hour.map(|window| view(window, five_hour_limit)),
            week: reading
                .week
                .map(|window| view(window, week_limit(start, most, window.resets_at, self.now()))),
        })
    }

    fn keep_quota(&self, told: Reading) -> Result<()> {
        let held = self.quota_reading()?;
        let next = Reading {
            five_hour: latest(held.five_hour, told.five_hour),
            week: latest(held.week, told.week),
        };
        if next != held {
            self.store().set_value(QUOTA_KEY, &serde_json::to_string(&next)?)?;
            self.emit(Event::Quota);
        }
        Ok(())
    }

    /// Asks Claude Code what is used: the sessions only tell it while they work, and the
    /// subscription is used elsewhere too.
    pub async fn refresh_quota(&self) -> Result<()> {
        let environment = claude_env(&self.0.deps.environment, &[]);
        let command = &self.0.deps.config.claude_command;
        let asked = Some("/usage".to_owned());
        match run_tool(&environment, command, &ASK_USAGE, asked, USAGE_TIMEOUT).await {
            Ok(output) => {
                let text = String::from_utf8_lossy(&output.stdout);
                self.keep_quota(read_usage(&text, &self.now().with_timezone(&Local)))
            }
            // The tools of the settings already tell when Claude Code cannot be run.
            Err(error) => {
                tracing::debug!("/usage: {error}");
                Ok(())
            }
        }
    }

    /// The status line of a session: keeps what it tells of the limits, and writes them back in it.
    pub fn on_status_line(&self, payload: &Value) -> Result<Option<String>> {
        if let Some(limits) = payload.get("rate_limits") {
            self.keep_quota(Reading {
                five_hour: read_window(limits, "five_hour"),
                week: read_window(limits, "seven_day"),
            })?;
        }
        let view = self.quota_view()?;
        let five_hour = view
            .five_hour
            .map(|window| tr!("5 h : {} %", "5 h: {}%", window.used_percent));
        let week = view
            .week
            .map(|window| tr!("7 jours : {} %", "7 days: {}%", window.used_percent));
        let parts: Vec<String> = five_hour.into_iter().chain(week).collect();
        Ok((!parts.is_empty()).then(|| format!("Atlas - {}", parts.join(", "))))
    }

    /// Whether what Atlas starts by itself still fits in what it may use. Unknown limits hold nothing back.
    pub(super) fn has_quota(&self) -> Result<bool> {
        let view = self.quota_view()?;
        Ok([view.five_hour, view.week]
            .iter()
            .flatten()
            .all(|window| window.used_percent < window.limit_percent))
    }

    /// When the subscription answers again, none while it does.
    fn spent_until(&self) -> Result<Option<DateTime<Utc>>> {
        let reading = self.quota_reading()?;
        Ok([reading.five_hour, reading.week]
            .into_iter()
            .flatten()
            .filter(|window| window.used >= NEARLY_SPENT)
            .map(|window| window.resets_at)
            .max())
    }

    /// `StopFailure`: the turn ended on a refusal. At the limit of the subscription the agent waits for
    /// the reset; any other refusal leaves it idle, which is watched already.
    pub fn on_stop_failure(&self, agent_id: &str, payload: &Value) -> Result<()> {
        if payload.get("error").and_then(Value::as_str) != Some("rate_limit") {
            return Ok(());
        }
        let Some(until) = self.spent_until()? else {
            return Ok(());
        };
        let is_first = {
            let mut paused = self.paused();
            let is_first = !paused.values().any(|held| *held == until);
            paused.insert(agent_id.to_owned(), until);
            is_first
        };
        if is_first {
            let time = until.with_timezone(&Local).format("%d/%m, %H:%M");
            let text = if self.is_on(RESUME, None)? {
                tr!(
                    "Le quota Claude est atteint. Les agents en cours sont en pause, je les reprends seul à la remise à zéro ({time}).",
                    "The Claude quota is spent. The agents at work are paused, I resume them by myself at the reset ({time})."
                )
            } else {
                tr!(
                    "Le quota Claude est atteint. Les agents en cours sont en pause ; la remise à zéro est prévue le {time}.",
                    "The Claude quota is spent. The agents at work are paused; the reset is due on {time}."
                )
            };
            self.post_message(&text, None, MessageExtras::default())?;
        }
        Ok(())
    }

    pub(super) fn is_paused(&self, agent_id: &str) -> bool {
        self.paused().contains_key(agent_id)
    }

    /// The agent shows signs of work: it waits for no reset.
    pub(super) fn unpause(&self, agent_id: &str) {
        self.paused().remove(agent_id);
    }

    /// Sends back to work the agents whose limit is over.
    pub fn resume_paused(&self) -> Result<()> {
        let now = self.now();
        let ready: Vec<String> = self
            .paused()
            .iter()
            .filter(|(_, until)| **until + RESUME_DELAY <= now)
            .map(|(agent_id, _)| agent_id.clone())
            .collect();
        for agent_id in ready {
            self.unpause(&agent_id);
            let is_waiting = self.is_on(RESUME, None)?
                && self.has_live_session(&agent_id)
                && self
                    .store()
                    .get_agent(&agent_id)?
                    .is_some_and(|agent| agent.status == AgentStatus::Working);
            if is_waiting {
                self.send_to_agent(&agent_id, CARRY_ON)?;
            }
        }
        Ok(())
    }

    /// Whether a session opened now would only be refused.
    pub(super) fn is_quota_spent(&self) -> Result<bool> {
        let view = self.quota_view()?;
        Ok([view.five_hour, view.week]
            .iter()
            .flatten()
            .any(|window| window.used_percent >= 100))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::contract::{SettingInput, SettingScope};
    use crate::testing::Env;

    /// In `minutes` from the start of the tests, in seconds.
    fn in_minutes(env: &Env, minutes: i64) -> i64 {
        (env.service.now() + Duration::minutes(minutes)).timestamp()
    }

    fn tell(env: &Env, five_hour: (f64, i64), week: (f64, i64)) -> Option<String> {
        let window = |(used, resets_at): (f64, i64)| json!({ "used_percentage": used, "resets_at": resets_at });
        env.service
            .on_status_line(&json!({ "rate_limits": { "five_hour": window(five_hour), "seven_day": window(week) } }))
            .expect("status line")
    }

    #[test]
    fn raises_the_limit_of_the_week_by_ten_a_day_after_the_third() {
        let now = DateTime::from_timestamp(1_800_000_000, 0).expect("date");
        let limit = |hours_left: i64| week_limit(50, 90, now + Duration::hours(hours_left), now);
        assert_eq!([167, 121, 97].map(limit), [50, 50, 50], "the first three days");
        assert_eq!([95, 71, 47, 23, 1].map(limit), [60, 70, 80, 90, 90]);
        assert_eq!(week_limit(95, 90, now + Duration::hours(1), now), 90);
    }

    #[test]
    fn reads_what_claude_code_answers_to_usage() {
        let at = |text: &str| text.parse::<DateTime<Utc>>().expect("date");
        let now = at("2026-12-29T09:00:00Z");
        let answer = "You are currently using your subscription\n\n\
            Current session: 21% used \u{b7} 4h 30m of 5h \u{b7} resets Dec 29 at 12:40pm (UTC)\n\
            Current week (all models): 7% used \u{b7} resets Jan 5, 2027 at 12am (UTC)\n\
            Current week (Fable): 80% used \u{b7} resets Jan 5, 2027 at 12am (UTC)\n";
        let window = |used: f64, resets_at: &str| {
            Some(Window {
                used,
                resets_at: at(resets_at),
            })
        };
        let reading = read_usage(answer, &now);
        assert_eq!(reading.five_hour, window(21.0, "2026-12-29T12:40:00Z"));
        assert_eq!(reading.week, window(7.0, "2027-01-05T00:00:00Z"));
        assert_eq!(read_reset("Jan 2 at 3pm", &now), Some(at("2027-01-02T15:00:00Z")));
        assert_eq!(read_reset("8:05am", &now), Some(at("2026-12-30T08:05:00Z")));
        for other in [
            "",
            "Current session: 0% used",
            "Current session: ?% used, resets soon (UTC)",
        ] {
            assert_eq!(read_usage(other, &now), Reading::default(), "{other}");
        }
    }

    #[tokio::test]
    async fn keeps_the_latest_word_on_each_window_and_forgets_one_that_was_reset() {
        let env = Env::new();
        assert_eq!(env.service.on_status_line(&json!({})).expect("unknown"), None);
        assert!(
            env.service.has_quota().expect("unknown"),
            "unknown limits hold nothing back"
        );
        let (soon, later) = (in_minutes(&env, 60), in_minutes(&env, 6 * 24 * 60));
        tell(&env, (42.4, soon), (31.0, later));
        // An idle session, still at what it was told an hour ago.
        tell(&env, (12.0, soon + 2), (30.0, later));
        let view = env.service.quota_view().expect("view");
        assert_eq!(view.five_hour.as_ref().map(|window| window.used_percent), Some(42));
        assert_eq!(view.week.map(|window| window.used_percent), Some(31));
        env.clock.advance_minutes(61);
        assert_eq!(env.service.quota_view().expect("reset").five_hour, None);
        // The new window starts over, whatever the former one had reached.
        tell(&env, (3.0, in_minutes(&env, 300)), (31.0, later));
        let view = env.service.quota_view().expect("new window");
        assert_eq!(view.five_hour.map(|window| window.used_percent), Some(3));
    }

    #[tokio::test]
    async fn stops_acting_by_itself_at_the_limit_the_master_set() {
        let env = Env::new();
        tell(&env, (80.0, in_minutes(&env, 60)), (10.0, in_minutes(&env, 9000)));
        assert!(!env.service.has_quota().expect("at the limit"));
        let input = SettingInput {
            key: QUOTA_FIVE_HOUR.to_owned(),
            value: Some("90".to_owned()),
            scope: SettingScope::Everywhere,
        };
        env.service.set_setting(&input).expect("setting");
        assert!(env.service.has_quota().expect("raised"));
        assert!(
            env.service.has_room().expect("room"),
            "what the master asked for still goes"
        );
    }

    #[tokio::test]
    async fn pauses_an_agent_at_the_limit_and_sends_it_back_to_work_after_the_reset() {
        let env = Env::new();
        let agent = env.launch_default().await;
        let refusal = json!({ "error": "rate_limit" });
        // Too many requests at once, far from the limit: the session is watched as usual.
        tell(&env, (40.0, in_minutes(&env, 60)), (10.0, in_minutes(&env, 9000)));
        env.service.on_stop_failure(&agent.id, &refusal).expect("passing");
        assert!(!env.service.is_paused(&agent.id));

        tell(&env, (100.0, in_minutes(&env, 60)), (10.0, in_minutes(&env, 9000)));
        let told = env.messages().len();
        env.service.on_stop_failure(&agent.id, &refusal).expect("spent");
        env.service.on_stop_failure(&agent.id, &refusal).expect("spent again");
        assert_eq!(env.messages().len(), told + 1, "told once");
        assert!(!env.service.has_room().expect("room"));
        let mut wakeups = env.wakeups();
        env.service.on_idle(&agent.id).expect("idle");
        assert!(
            wakeups.try_recv().is_err(),
            "nobody looks into an agent that waits for a reset"
        );

        env.service.resume_paused().expect("too early");
        assert!(!env.terminals.last().written().contains(CARRY_ON));
        env.clock.advance_minutes(63);
        env.service.resume_paused().expect("reset");
        assert!(env.terminals.last().written().contains(CARRY_ON));
        assert!(!env.service.is_paused(&agent.id));
    }

    #[tokio::test]
    async fn leaves_alone_an_agent_that_carried_on_by_itself() {
        let env = Env::new();
        let agent = env.launch_default().await;
        tell(&env, (100.0, in_minutes(&env, 60)), (10.0, in_minutes(&env, 9000)));
        env.service
            .on_stop_failure(&agent.id, &json!({ "error": "rate_limit" }))
            .expect("spent");
        env.clock.advance_minutes(61);
        env.service.on_post_tool_use(&agent.id).expect("at work");
        env.clock.advance_minutes(5);
        env.service.resume_paused().expect("reset");
        assert!(!env.terminals.last().written().contains(CARRY_ON));
    }
}
