// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of the habits: what Atlas does by itself, in the words of the master, and
//! what it understood of them.

use serde::{Deserialize, Serialize};

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HabitState {
    /// Its words were just written: Atlas is working out when it applies.
    Reading,
    On,
    /// Turned off by the master, or a single date that is past.
    Off,
    /// Atlas cannot tell when it applies, or has no way to know it.
    Unclear,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HabitView {
    pub id: String,
    /// The words of the master.
    pub text: String,
    pub state: HabitState,
    /// When it applies, written from what the daemon will really watch.
    pub when: Option<String>,
    /// What Atlas does then.
    pub action: Option<String>,
    pub exception: Option<String>,
    /// Its project; none for all of them.
    pub project: Option<String>,
    /// Why it is unclear.
    pub problem: Option<String>,
    /// Its next time, when it has one.
    pub next_at: Option<String>,
    /// The Python Atlas wrote to check it, which only wakes it when there is something to tell.
    pub script: Option<String>,
    pub last_run_at: Option<String>,
    /// None for a habit of the master.
    pub point: Option<PointView>,
}

/// The points of the day, which every master has, turned on or not.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DayPoint {
    Morning,
    Afternoon,
    Evening,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PointView {
    pub kind: DayPoint,
    /// `HH:MM`, on the clock of the machine.
    pub time: String,
    /// From 1 for Monday to 7 for Sunday.
    pub days: Vec<u8>,
}

/// Body of `POST /api/habits`: the master writes one in his words.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CreateHabitInput {
    pub text: String,
}

/// Body of `POST /api/habits/:id`: new words, or turning it on or off. What is absent stays.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChangeHabitInput {
    pub text: Option<String>,
    pub is_on: Option<bool>,
    /// The hour and the days of a point of the day, as in `PointView`.
    pub time: Option<String>,
    pub days: Option<Vec<u8>>,
}
