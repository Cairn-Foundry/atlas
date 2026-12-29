// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the clients see of the settings: their value for a scope, and where it comes from.

use serde::{Deserialize, Serialize};

/// Where a setting holds. The most precise one wins.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum SettingScope {
    Everywhere,
    /// The project of this name.
    Project {
        name: String,
    },
    /// The channel of this id.
    Channel {
        id: String,
    },
}

/// A setting and its value in one scope.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SettingView {
    pub key: String,
    pub value: String,
    pub scope: SettingScope,
}

/// Body of `POST /api/settings`: the master sets a value himself.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingInput {
    pub key: String,
    /// None goes back to the wider scope, or to the default.
    pub value: Option<String>,
    pub scope: SettingScope,
}

/// Where the master stands in the welcome.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OnboardingStep {
    Discover,
    Tone,
    Autonomy,
    Habits,
    Projects,
    Done,
}

super::channels::named!(OnboardingStep {
    Discover => "discover",
    Tone => "tone",
    Autonomy => "autonomy",
    Habits => "habits",
    Projects => "projects",
    Done => "done",
});

/// Body of `POST /api/onboarding`.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct OnboardingInput {
    pub step: OnboardingStep,
}
