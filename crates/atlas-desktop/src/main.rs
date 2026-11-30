// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Atlas desktop shell: a native window on the factory and an icon in the menu bar or tray.
//!
//! The shell carries the front; the factory itself lives in the daemon, a separate process the
//! shell starts when none runs and whose address and token it hands to its own page only.
//! Closing the window hides it; the daemon and its agents carry on until asked to stop. On Linux,
//! where a desktop may show no tray to bring it back, closing the window quits the shell instead.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod daemon;
mod update;

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use atlas_i18n::{Language, tr};
use atlas_link::CHANNEL;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const MAIN_WINDOW: &str = "main";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest the shell waits for a daemon it asked to stop.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// Version of the daemon this shell ships: both are built from the same workspace.
const SHIPPED_VERSION: &str = env!("CARGO_PKG_VERSION");
const MENU_OPEN: &str = "open";
const MENU_QUIT_SHELL: &str = "quit-shell";
const MENU_STOP_DAEMON: &str = "stop-daemon";

/// Held while the daemon is being started, so two callers do not start two.
struct Startup(Mutex<()>);

/// What the page needs to call the daemon: nothing else on this machine is told the token.
#[derive(Serialize)]
struct DaemonConnection {
    url: String,
    token: String,
}

/// Makes sure a daemon runs, starting one when none answers, and tells how to call it.
fn connect(app: &AppHandle) -> Result<DaemonConnection, String> {
    let startup = app.state::<Startup>();
    let _starting = startup.0.lock().unwrap_or_else(PoisonError::into_inner);
    let home = atlas_link::atlas_home();
    let port = atlas_link::configured_port(&home).map_err(|error| error.to_string())?;
    let startup = daemon::startup_for(atlas_link::running_version(port).as_deref(), SHIPPED_VERSION);
    if startup == daemon::StartupPlan::Replace {
        // Its agents lose their sessions: the new daemon shows them stopped, ready to be resumed.
        atlas_link::stop(port, &home).map_err(|error| {
            tr!(
                "Le daemon d'une autre version d'Atlas n'a pas pu être arrêté : {error}",
                "The daemon of another version of Atlas could not be stopped: {error}"
            )
        })?;
        if !daemon::wait_until_stopped(port, STOP_TIMEOUT) {
            return Err(tr!(
                "Le daemon d'une autre version d'Atlas répond encore sur le port {port}.",
                "The daemon of another version of Atlas still answers on port {port}."
            ));
        }
    }
    if startup != daemon::StartupPlan::Reuse {
        let mut child = daemon::daemon_binary()
            .and_then(|binary| daemon::spawn_detached(&binary, &home))
            .map_err(|error| {
                tr!(
                    "Le daemon n'a pas pu démarrer : {error}",
                    "The daemon could not start: {error}"
                )
            })?;
        let is_running = daemon::wait_until_running(port, &mut child, STARTUP_TIMEOUT);
        // Reaps the daemon if it ends before the shell; it is never killed from here.
        std::thread::spawn(move || child.wait());
        if !is_running {
            return Err(tr!(
                "Le daemon ne répond pas sur le port {port}.\nJournal : {}",
                "The daemon does not answer on port {port}.\nLog: {}",
                daemon::log_path(&home).display()
            ));
        }
    }
    let token = atlas_link::read_token(&home).map_err(|error| {
        tr!(
            "Jeton du daemon illisible : {error}",
            "Token of the daemon unreadable: {error}"
        )
    })?;
    Ok(DaemonConnection {
        url: atlas_link::daemon_url(port),
        token,
    })
}

/// Called by the page when it loads, and again when the user retries after a failed start.
#[tauri::command]
async fn connect_to_daemon(app: AppHandle) -> Result<DaemonConnection, String> {
    tauri::async_runtime::spawn_blocking(move || connect(&app))
        .await
        .map_err(|error| error.to_string())?
}

/// Brings the window back; a daemon stopped meanwhile is started again, and the page finds it by itself.
fn show_factory(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
    // A port that cannot be read is reported by connect.
    if !atlas_link::configured_port(&atlas_link::atlas_home()).is_ok_and(atlas_link::is_running) {
        let app = app.clone();
        std::thread::spawn(move || {
            if let Err(error) = connect(&app) {
                eprintln!("[atlas] {error}");
            }
        });
    }
}

/// Stops the daemon of this machine and waits for it to be gone; the error says why it may still run.
fn stop_daemon() -> Result<(), String> {
    let home = atlas_link::atlas_home();
    // Without its port the daemon cannot be found, let alone stopped.
    let port = atlas_link::configured_port(&home).map_err(|error| error.to_string())?;
    if let Err(error) = atlas_link::stop(port, &home) {
        eprintln!(
            "[atlas] {}",
            tr!(
                "arrêt du daemon impossible : {error}",
                "the daemon could not be stopped: {error}"
            )
        );
    }
    if atlas_link::is_running(port) && !daemon::wait_until_stopped(port, STOP_TIMEOUT) {
        return Err(tr!(
            "le daemon répond encore sur le port {port}",
            "the daemon still answers on port {port}"
        ));
    }
    Ok(())
}

/// Stops the daemon, then quits. A daemon that would not stop keeps the shell open on the factory:
/// quitting would tell the master that his agents stopped while they carry on.
fn stop_daemon_and_quit(app: &AppHandle) {
    match stop_daemon() {
        Ok(()) => app.exit(0),
        Err(error) => {
            eprintln!(
                "[atlas] {}",
                tr!(
                    "{error} : l'interface reste ouverte",
                    "{error}: the interface stays open"
                )
            );
            show_factory(app);
        }
    }
}

/// The items of the tray menu, kept so they can be worded again when the language changes.
struct TrayLabels {
    open: MenuItem<tauri::Wry>,
    quit_shell: MenuItem<tauri::Wry>,
    stop_daemon: MenuItem<tauri::Wry>,
}

fn open_label() -> String {
    tr!("Ouvrir {}", "Open {}", CHANNEL.app_name())
}

fn quit_shell_label() -> String {
    tr!(
        "Quitter l'interface (les agents continuent)",
        "Quit the interface (the agents carry on)"
    )
}

fn stop_daemon_label() -> String {
    tr!("Arrêter {} et ses agents", "Stop {} and its agents", CHANNEL.app_name())
}

/// Called by the page with the language the factory speaks, at start and each time the master
/// changes it: the shell speaks the system's until then.
#[tauri::command]
fn set_language(app: AppHandle, language: Language) {
    atlas_i18n::set_current(language);
    // No tray on a machine that lacks its library: nothing to word again.
    if let Some(labels) = app.try_state::<TrayLabels>() {
        let _ = labels.open.set_text(open_label());
        let _ = labels.quit_shell.set_text(quit_shell_label());
        let _ = labels.stop_daemon.set_text(stop_daemon_label());
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, MENU_OPEN, open_label(), true, None::<&str>)?;
    let quit_shell = MenuItem::with_id(app, MENU_QUIT_SHELL, quit_shell_label(), true, None::<&str>)?;
    let stop_daemon = MenuItem::with_id(app, MENU_STOP_DAEMON, stop_daemon_label(), true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[&open, &PredefinedMenuItem::separator(app)?, &quit_shell, &stop_daemon],
    )?;
    let mut tray = TrayIconBuilder::with_id("atlas")
        .tooltip(CHANNEL.app_name())
        .menu(&menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_OPEN => show_factory(app),
            MENU_QUIT_SHELL => app.exit(0),
            MENU_STOP_DAEMON => stop_daemon_and_quit(app),
            _ => {}
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    app.manage(TrayLabels {
        open,
        quit_shell,
        stop_daemon,
    });
    Ok(())
}

fn main() {
    // The language of the system until the page tells which one the factory speaks.
    atlas_i18n::set_current(Language::system());
    let context = tauri::generate_context!();
    let mut builder = tauri::Builder::default();
    // A build the release job gave no source of updates runs without the plugin: it has nothing to
    // check, and the plugin would refuse to start without its configuration.
    let is_updatable = update::is_configured(context.config());
    if is_updatable {
        builder = builder.plugin(tauri_plugin_updater::Builder::new().build());
    }
    let app = builder
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_factory(app)))
        // The page's context menu pastes through it: WebKit's own clipboard read asks for a second click.
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(Startup(Mutex::new(())))
        .manage(update::PendingUpdate::new(is_updatable))
        .invoke_handler(tauri::generate_handler![
            connect_to_daemon,
            set_language,
            update::check_for_update,
            update::install_update
        ])
        .setup(|app| {
            let window = WebviewWindowBuilder::new(app, MAIN_WINDOW, WebviewUrl::App("index.html".into()))
                .title(CHANNEL.app_name())
                .inner_size(1440.0, 900.0)
                .min_inner_size(960.0, 600.0)
                // A link of the page (a merge request, a link in a report) opens in the browser of
                // the machine: the shell has no second window, and without this the click is lost.
                .on_new_window(|url, _features| {
                    if matches!(url.scheme(), "http" | "https")
                        && let Err(error) = tauri_plugin_opener::open_url(url.as_str(), None::<&str>)
                    {
                        eprintln!(
                            "[atlas] {}",
                            tr!(
                                "ouverture de {url} impossible : {error}",
                                "{url} could not be opened: {error}"
                            )
                        );
                    }
                    NewWindowResponse::Deny
                })
                .build()?;
            let hidden = window.clone();
            window.on_window_event(move |event| {
                // The window is a view on the factory: closing it hides it, the tray brings it back.
                // Not on Linux: stock GNOME shows no tray, and a hidden window would be out of reach.
                // The shell quits there, the daemon carries on, and the next launch finds it.
                if let WindowEvent::CloseRequested { api, .. } = event
                    && cfg!(not(target_os = "linux"))
                {
                    api.prevent_close();
                    let _ = hidden.hide();
                }
            });
            let handle = app.handle().clone();
            // The tray library of Linux is loaded when the icon is built and panics when the machine
            // lacks it: the factory opens without its tray rather than not at all.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| build_tray(&handle))) {
                Ok(built) => built?,
                Err(_) => eprintln!(
                    "[atlas] {}",
                    tr!(
                        "icône de la barre indisponible sur cette machine",
                        "tray icon unavailable on this machine"
                    )
                ),
            }
            Ok(())
        })
        .build(context)
        .expect("Atlas could not start");

    app.run(|_app, _event| {
        // A click on the Dock icon while the window is hidden.
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = _event {
            show_factory(_app);
        }
    });
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use atlas_link::Channel;
    use serde_json::{Value, json};

    const STABLE_CONFIG: &str = include_str!("../tauri.conf.json");
    const BETA_OVERLAY: &str = include_str!("../tauri.beta.conf.json");
    const SIDECAR_SCRIPT: &str = include_str!("../../../front/scripts/prepare-sidecar.mjs");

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
    fn each_channel_bundles_the_daemon_its_shell_looks_for() {
        for (config, channel) in [(STABLE_CONFIG, Channel::Stable), (BETA_OVERLAY, Channel::Beta)] {
            let stem = channel.daemon_binary_stem();
            assert_eq!(
                parsed(config)["bundle"]["externalBin"],
                json!([format!("binaries/{stem}")])
            );
            assert!(SIDECAR_SCRIPT.contains(&format!("'{stem}'")), "{stem}");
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
