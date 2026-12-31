// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! What the master chose for this window and read in it, kept in the folder of Atlas: theme, language, folded sections.

use std::collections::{BTreeSet, HashMap};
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
    pub is_steps_open: bool,
    pub is_merge_requests_open: bool,
    pub is_code_open: bool,
    pub is_usage_open: bool,
    pub is_done_steps_open: bool,
    /// The colours of the languages in the changes of a merge request.
    /// Not `isCodeHighlighted`: files hold a false there that the master never picked.
    pub is_code_colored: bool,
    /// When the last message the master read in the main thread was written.
    pub main_read_at: Option<String>,
    /// What the master already saw waiting in each channel, by the id of the channel.
    pub seen_waits: HashMap<String, String>,
    /// When the last message the master read in each channel was written, by the id of the channel.
    pub channels_read_at: HashMap<String, String>,
    /// The tasks the master already had on the sheet, by their id. None before the first list is read:
    /// what was there already is no news.
    pub seen_tasks: Option<BTreeSet<String>>,
    /// The groups folded in the lists of tasks and of merge requests.
    pub folded_groups: BTreeSet<String>,
    /// The sections of each list the master put in another order, by the name of the list.
    pub section_order: HashMap<String, Vec<String>>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            is_dark: None,
            language: None,
            is_steps_open: true,
            is_merge_requests_open: true,
            is_code_open: true,
            is_usage_open: false,
            is_done_steps_open: false,
            is_code_colored: true,
            main_read_at: None,
            seen_waits: HashMap::new(),
            channels_read_at: HashMap::new(),
            seen_tasks: None,
            folded_groups: BTreeSet::new(),
            section_order: HashMap::new(),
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

    /// Folds a group of a list, or opens it again.
    pub fn toggle_group(cx: &mut App, group: &str) {
        Self::change(cx, |preferences| {
            if !preferences.folded_groups.remove(group) {
                preferences.folded_groups.insert(group.to_owned());
            }
        });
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
        // Written by the versions that left the colours off until they were asked for.
        let read: Preferences = serde_json::from_str(r#"{ "isCodeHighlighted": false }"#).expect("preferences");
        assert!(read.is_code_colored);
    }
}
