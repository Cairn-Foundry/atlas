// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the master chose for this window, kept in the folder of Atlas: theme, widths, folded sections.

use std::fs;
use std::path::PathBuf;

use atlas_i18n::Language;
use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};

const FILE: &str = "desktop.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    /// None follows the theme of the system.
    pub is_dark: Option<bool>,
    /// What the factory spoke last, for the screens shown before the daemon answers.
    pub language: Option<Language>,
    /// None while the default width holds, which grows with the window.
    pub orchestrator_width: Option<f32>,
    pub is_steps_open: bool,
    pub is_merge_requests_open: bool,
    pub is_code_open: bool,
    pub is_usage_open: bool,
    pub is_done_steps_open: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            is_dark: None,
            language: None,
            orchestrator_width: None,
            is_steps_open: true,
            is_merge_requests_open: true,
            is_code_open: true,
            is_usage_open: false,
            is_done_steps_open: false,
        }
    }
}

impl Global for Preferences {}

fn path() -> PathBuf {
    atlas_link::atlas_home().join(FILE)
}

impl Preferences {
    /// The stored choices; the defaults when there are none, or when they cannot be read.
    pub fn load() -> Self {
        fs::read_to_string(path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn of(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    /// Changes the choices and stores them; a failed write only loses them at the next start.
    pub fn change(cx: &mut App, change: impl FnOnce(&mut Self)) {
        let preferences = cx.global_mut::<Self>();
        change(preferences);
        let stored = serde_json::to_string_pretty(preferences).map_err(std::io::Error::from);
        if let Err(error) = stored.and_then(|text| fs::write(path(), text)) {
            eprintln!("[atlas] preferences not stored: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_another_version_keeps_what_it_knows() {
        let read: Preferences = serde_json::from_str(r#"{ "isDark": true, "unknown": 1 }"#).expect("preferences");
        assert_eq!(read.is_dark, Some(true));
        assert!(read.is_steps_open && !read.is_usage_open);
    }
}
