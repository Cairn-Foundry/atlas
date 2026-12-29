// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Running the application of a project from the folder of an agent, for the master to try it.

use std::net::{Ipv4Addr, Ipv6Addr, TcpListener};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::process::{Child, Command};

use crate::process_tree::{TreeKiller, in_own_group};

/// Shorter than what the client waits for an answer.
const START_LIMIT: Duration = Duration::from_secs(50);
const CHECK_INTERVAL: Duration = Duration::from_millis(200);
const PORT_MARK: &str = "{port}";
const LOG_LINES: usize = 5;

/// The application of a project, running until this is dropped.
pub struct Preview {
    pub port: u16,
    killer: TreeKiller,
}

/// How a start ended.
pub enum Start {
    Ready,
    /// It ended by itself, with the last lines it wrote.
    Ended(String),
    /// It runs, and nothing listens on its port.
    Silent,
}

fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port())
}

impl Preview {
    /// Starts `command` in `folder` with a free port, in `PORT` and in place of `{port}`.
    pub fn start(command: &str, folder: &str, log_path: &Path) -> std::io::Result<(Self, Child)> {
        let port = free_port()?;
        let log = std::fs::File::create(log_path)?;
        let errors = log.try_clone()?;
        let (shell, run_flag) = if cfg!(windows) { ("cmd", "/C") } else { ("sh", "-c") };
        let mut process = Command::new(shell);
        let child = in_own_group(&mut process)
            .args([run_flag, &command.replace(PORT_MARK, &port.to_string())])
            .current_dir(folder)
            .env("PORT", port.to_string())
            // Atlas opens the page once it is there.
            .env("BROWSER", "none")
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(errors)
            .kill_on_drop(true)
            .spawn()?;
        let killer = TreeKiller::new(child.id());
        Ok((Self { port, killer }, child))
    }

    /// The command ended by itself: its process id is no longer its own.
    pub fn forget(mut self) {
        self.killer.disarm();
    }
}

async fn is_listening(port: u16) -> bool {
    // Some servers listen on one of the two addresses of localhost only.
    TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await.is_ok()
        || TcpStream::connect((Ipv6Addr::LOCALHOST, port)).await.is_ok()
}

/// Waits for the application to listen, as long as `is_running` holds.
pub async fn wait_until_ready(port: u16, log_path: &Path, is_running: impl Fn() -> bool) -> Start {
    wait_within(port, log_path, is_running, START_LIMIT).await
}

async fn wait_within(port: u16, log_path: &Path, is_running: impl Fn() -> bool, limit: Duration) -> Start {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        if !is_running() {
            return Start::Ended(last_lines(log_path));
        }
        if is_listening(port).await {
            return Start::Ready;
        }
        if tokio::time::Instant::now() >= deadline {
            return Start::Silent;
        }
        tokio::time::sleep(CHECK_INTERVAL).await;
    }
}

fn last_lines(log_path: &Path) -> String {
    let log = std::fs::read(log_path).unwrap_or_default();
    let log = String::from_utf8_lossy(&log);
    let lines: Vec<&str> = log.lines().filter(|line| !line.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(LOG_LINES)..].join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn waits_for_the_port_and_gives_up_on_an_application_that_ignores_it() {
        let log = Path::new("/nonexistent/atlas/preview.log");
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("port");
        let port = listener.local_addr().expect("address").port();
        let short = Duration::from_millis(50);
        assert!(matches!(wait_within(port, log, || true, short).await, Start::Ready));
        drop(listener);
        assert!(matches!(wait_within(port, log, || true, short).await, Start::Silent));
        assert!(matches!(wait_within(port, log, || false, short).await, Start::Ended(_)));
    }
}
