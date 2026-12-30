// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Where the update of the application stands: looked for at start and every six hours, installed on request.

use std::cell::Cell;
use std::time::Duration;

use anyhow::{Result, anyhow};
use atlas_i18n::tr;
use chrono::{DateTime, Local};
use gpui_kit::{AppContext as _, Context, Task};

use crate::connection;
use crate::update::{self, Available, Restart, Source};

/// After the start, which has better to do with the network and the processor.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(5);
const CHECK_INTERVAL: Duration = Duration::from_hours(6);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Checking,
    /// The share downloaded, in percent, when the size is known; 100 from the installation on.
    Installing(Option<u8>),
}

pub struct Updater {
    source: Option<Source>,
    pub phase: Phase,
    /// Kept after an installation that failed: it can be tried again.
    pub available: Option<Available>,
    pub checked_at: Option<DateTime<Local>>,
    /// Why the last check asked for, or the last installation, failed.
    pub failure: Option<String>,
    _checks: Task<()>,
}

fn percent(downloaded: u64, total: Option<u64>) -> Option<u8> {
    let total = total.filter(|total| *total > 0)?;
    u8::try_from((downloaded.saturating_mul(100) / total).min(100)).ok()
}

impl Updater {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let source = Source::of_this_build();
        let checks = if source.is_some() {
            cx.spawn(async move |this, cx| {
                let mut delay = FIRST_CHECK_DELAY;
                loop {
                    cx.background_executor().timer(delay).await;
                    if this.update(cx, |this, cx| this.check(true, cx)).is_err() {
                        return;
                    }
                    delay = CHECK_INTERVAL;
                }
            })
        } else {
            Task::ready(())
        };
        Self {
            source,
            phase: Phase::Idle,
            available: None,
            checked_at: None,
            failure: None,
            _checks: checks,
        }
    }

    #[cfg(test)]
    pub fn offer(&mut self, version: &str) {
        self.source = Some(Source::nowhere());
        self.available = Some(Available::named(version));
    }

    /// False for a build without a source, which can look for nothing.
    pub fn is_enabled(&self) -> bool {
        self.source.is_some()
    }

    /// A silent check that fails leaves everything as it was: nobody asked for it.
    pub fn check(&mut self, is_silent: bool, cx: &mut Context<Self>) {
        let Some(source) = self.source.filter(|_| self.phase == Phase::Idle) else {
            return;
        };
        self.phase = Phase::Checking;
        if !is_silent {
            self.failure = None;
        }
        cx.notify();
        let answer = cx.background_spawn(async move { update::check(source) });
        cx.spawn(async move |this, cx| {
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| this.end_check(answer, is_silent, cx));
        })
        .detach();
    }

    fn end_check(&mut self, answer: Result<Option<Available>>, is_silent: bool, cx: &mut Context<Self>) {
        self.phase = Phase::Idle;
        match answer {
            Ok(available) => {
                self.available = available;
                self.checked_at = Some(Local::now());
                self.failure = None;
            }
            Err(error) if is_silent => eprintln!("[atlas] update check failed: {error:#}"),
            Err(error) => {
                self.failure = Some(tr!(
                    "La recherche de mise à jour a échoué : {error:#}",
                    "The update check failed: {error:#}"
                ));
            }
        }
        cx.notify();
    }

    /// Downloads the update, stops the daemon, whose binary is replaced too, then starts the new version.
    pub fn install(&mut self, cx: &mut Context<Self>) {
        let (Some(source), Some(available), Phase::Idle) = (self.source, self.available.clone(), self.phase) else {
            return;
        };
        self.phase = Phase::Installing(None);
        self.failure = None;
        cx.notify();
        let (sender, progress) = async_channel::unbounded();
        let download = cx.background_spawn(async move {
            let shown = Cell::new(None);
            update::download(source, &available, |downloaded, total| {
                let percent = percent(downloaded, total);
                if shown.replace(percent) != percent {
                    let _ = sender.send_blocking(percent);
                }
            })
        });
        cx.spawn(async move |this, cx| {
            while let Ok(percent) = progress.recv().await {
                // The installation itself has nothing to count.
                let percent = percent.map(|percent| percent.min(99));
                if this
                    .update(cx, |this, cx| this.show(Phase::Installing(percent), cx))
                    .is_err()
                {
                    return;
                }
            }
            let package = match download.await {
                Ok(package) => package,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.fail(
                            tr!(
                                "Le téléchargement de la mise à jour a échoué : {error:#}",
                                "The download of the update failed: {error:#}"
                            ),
                            cx,
                        );
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| this.show(Phase::Installing(Some(100)), cx));
            let installed = cx
                .background_spawn(async move {
                    connection::without_daemon(|| update::install(&package).map_err(|error| format!("{error:#}")))
                        .map_err(|error| anyhow!(error))
                })
                .await;
            let _ = this.update(cx, |this, cx| match installed {
                Ok(Restart::Open(path)) => {
                    cx.set_restart_path(path);
                    cx.restart();
                }
                Ok(Restart::ByInstaller) => cx.quit(),
                Err(error) => this.fail(
                    tr!(
                        "L'installation de la mise à jour a échoué : {error}",
                        "The installation of the update failed: {error}"
                    ),
                    cx,
                ),
            });
        })
        .detach();
    }

    fn show(&mut self, phase: Phase, cx: &mut Context<Self>) {
        self.phase = phase;
        cx.notify();
    }

    fn fail(&mut self, reason: String, cx: &mut Context<Self>) {
        self.failure = Some(reason);
        self.show(Phase::Idle, cx);
    }

    /// What the installation is doing, for the header and the settings; None when none runs.
    pub fn progress(&self) -> Option<String> {
        match self.phase {
            Phase::Installing(Some(100)) => Some(tr!("Redémarrage...", "Restarting...")),
            Phase::Installing(Some(percent)) => Some(tr!("Téléchargement {percent} %", "Downloading {percent}%")),
            Phase::Installing(None) => Some(tr!("Téléchargement...", "Downloading...")),
            Phase::Idle | Phase::Checking => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_share_downloaded_is_unknown_without_a_size() {
        assert_eq!(percent(10, None), None);
        assert_eq!(percent(10, Some(0)), None);
        assert_eq!(percent(999, Some(1000)), Some(99));
        assert_eq!(percent(2000, Some(1000)), Some(100));
    }
}
