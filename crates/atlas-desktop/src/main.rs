// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Atlas desktop: a native window on the factory, drawn with GPUI.
//!
//! The factory itself lives in the daemon, a separate process started when none runs. Closing the
//! window leaves the daemon and its agents at work until they are asked to stop.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod accounts;
mod behaviour;
#[cfg(all(test, target_os = "macos"))]
mod captures;
mod channel_text;
mod chat_card;
mod client;
mod composer;
mod connection;
mod conversation;
mod daemon;
mod deliveries;
mod factory;
mod file_icons;
mod format;
mod frames;
mod groups;
#[cfg(any(target_os = "linux", test))]
mod gtk_modules;
mod habits;
mod icons;
mod lazy;
mod logger;
mod markdown;
mod mentions;
mod merge_request_card;
mod merge_requests;
mod message_history;
mod model;
mod navigation;
mod points;
mod preferences;
mod projects;
mod quota;
mod recap;
mod references;
mod resident;
mod session_sidebar;
mod session_view;
mod settings;
mod settings_usage;
mod shell;
mod single_instance;
mod sticky;
mod store;
mod syntax;
mod tasks;
mod terminal;
mod terminal_keys;
mod text_menu;
mod theme;
mod thread;
mod thread_card;
mod tray;
mod ui;
mod update;
mod updater;
mod welcome;
mod workflow;

use async_channel::Receiver;
use gpui_kit::{App, AppContext as _, Bounds, QuitMode, TaskExt as _, WindowBounds, WindowOptions, px, size};

use crate::preferences::Preferences;
use crate::shell::Shell;
use crate::store::Store;

fn window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
    let name = atlas_link::CHANNEL.app_name();
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(960.0), px(600.0))),
        // The desktop entry names the executable: a Linux dock finds the icon of the window with it.
        app_id: std::env::current_exe()
            .ok()
            .and_then(|binary| Some(binary.file_stem()?.to_string_lossy().into_owned())),
        ..adret::window_options(name, cx)
    }
}

fn start(preferences: Preferences, launches: Receiver<()>, cx: &mut App) {
    gpui_kit::init(cx);
    terminal::init(cx);
    deliveries::init(cx);
    theme::init(cx);
    store::speak(atlas_i18n::current(), cx);
    let is_dark = preferences
        .is_dark
        .unwrap_or_else(|| theme::is_dark(cx.window_appearance()));
    cx.set_global(preferences);
    theme::show(is_dark, cx);
    let store = cx.new(Store::new);
    resident::start(&store, launches, cx);
    let options = window_options(cx);
    gpui_kit::open_window(options, cx, move |window, cx| {
        let shell = cx.new(|cx| Shell::new(store, window, cx));
        resident::keep_window(shell.clone(), window, cx);
        window
            .observe_window_appearance(|window, cx| {
                // The theme the master picked holds, whatever the system shows.
                if Preferences::of(cx).is_dark.is_none() {
                    theme::show(theme::is_dark(window.appearance()), cx);
                }
            })
            .detach();
        shell
    })
    .detach_and_log_err(cx);
    cx.activate(true);
}

fn main() {
    #[cfg(target_os = "linux")]
    gtk_modules::drop_built_in();
    logger::start();
    let preferences = Preferences::load();
    // Until the daemon tells which one the factory speaks.
    atlas_i18n::set_current(preferences.language.unwrap_or_else(atlas_i18n::Language::system));
    let Some(launches) = single_instance::claim(&atlas_link::atlas_home()) else {
        return;
    };
    let application = gpui_kit::application().with_quit_mode(QuitMode::Explicit);
    application.on_reopen(resident::show_factory);
    application.run(move |cx| start(preferences, launches, cx));
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use atlas_link::Channel;
    use serde_json::{Value, json};

    const STABLE_CONFIG: &str = include_str!("../tauri.conf.json");
    const BETA_OVERLAY: &str = include_str!("../tauri.beta.conf.json");
    const PACKAGE_SCRIPT: &str = include_str!("../../../packaging/package.sh");

    fn parsed(source: &str) -> Value {
        serde_json::from_str(source).expect("json")
    }

    #[test]
    fn the_beta_overlay_names_an_application_of_its_own() {
        let (stable, beta) = (parsed(STABLE_CONFIG), parsed(BETA_OVERLAY));
        assert_eq!(stable["productName"], Channel::Stable.app_name());
        assert_eq!(beta["productName"], Channel::Beta.app_name());
        assert_eq!(stable["identifier"], "com.bonneton-dev.cairn-foundry.atlas");
        assert_eq!(beta["identifier"], "com.bonneton-dev.cairn-foundry.atlas.beta");
        // Without `mainBinaryName` the bundle takes the name of the cargo package, as the stable one does.
        assert_eq!(stable.get("mainBinaryName"), None);
        assert_eq!(beta["mainBinaryName"], "atlas-beta");
        assert_ne!(beta["mainBinaryName"], env!("CARGO_PKG_NAME"));
    }

    #[test]
    fn each_channel_bundles_the_daemon_its_client_looks_for() {
        for (config, channel) in [(STABLE_CONFIG, Channel::Stable), (BETA_OVERLAY, Channel::Beta)] {
            let stem = channel.daemon_binary_stem();
            assert_eq!(
                parsed(config)["bundle"]["externalBin"],
                json!([format!("binaries/{stem}")])
            );
            assert!(PACKAGE_SCRIPT.contains(&format!("daemon={stem}\n")), "{stem}");
        }
    }

    #[test]
    fn the_beta_has_every_icon_of_the_stable_one_and_none_of_its_files() {
        let (stable, beta) = (parsed(STABLE_CONFIG), parsed(BETA_OVERLAY));
        let stable = stable["bundle"]["icon"].as_array().expect("icons");
        let beta = beta["bundle"]["icon"].as_array().expect("icons");
        assert_eq!(beta.len(), stable.len());
        let folder = Path::new(env!("CARGO_MANIFEST_DIR"));
        for (stable, beta) in stable.iter().zip(beta) {
            let (stable, beta) = (stable.as_str().expect("path"), beta.as_str().expect("path"));
            assert_eq!(beta, stable.replacen("icons/", "icons-beta/", 1));
            assert_ne!(
                std::fs::read(folder.join(beta)).expect("beta icon"),
                std::fs::read(folder.join(stable)).expect("stable icon"),
                "{beta}"
            );
        }
    }
}
