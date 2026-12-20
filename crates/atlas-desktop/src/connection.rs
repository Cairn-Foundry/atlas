// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Finds the daemon of this machine, starting or replacing it when needed, and stops it on request.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use atlas_i18n::tr;

use crate::client::DaemonClient;
use crate::daemon;

const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest the client waits for a daemon it asked to stop.
const STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// Version of the daemon this client ships: both are built from the same workspace.
const SHIPPED_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Held while the daemon is being started or stopped, so two callers do not start two.
static STARTUP: Mutex<()> = Mutex::new(());

/// Makes sure a daemon runs, starting one when none answers, and tells how to call it. Blocking.
pub fn connect() -> Result<DaemonClient, String> {
    let _starting = STARTUP.lock().unwrap_or_else(PoisonError::into_inner);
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
        // Reaps the daemon if it ends before the client; it is never killed from here.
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
    Ok(DaemonClient::new(port, &token))
}

/// Stops the daemon of this machine and waits for it to be gone; the error says why it may still run.
pub fn stop_daemon() -> Result<(), String> {
    // The store looks for a lost daemon, and would start again the one being stopped.
    let _stopping = STARTUP.lock().unwrap_or_else(PoisonError::into_inner);
    stop()
}

/// Replaces the files of Atlas while no daemon runs, then keeps any from starting: this client is
/// about to end. When it fails the daemon is started again.
pub fn without_daemon<T>(replace: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let replacing = STARTUP.lock().unwrap_or_else(PoisonError::into_inner);
    let replaced = stop().and_then(|()| replace());
    if replaced.is_ok() {
        std::mem::forget(replacing);
        return replaced;
    }
    drop(replacing);
    if let Err(error) = connect() {
        eprintln!("[atlas] {error}");
    }
    replaced
}

fn stop() -> Result<(), String> {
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
