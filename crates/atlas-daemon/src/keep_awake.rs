// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Keeps the machine awake with the command of its system, when the master wants it.

use std::collections::HashSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use tokio::sync::broadcast::error::RecvError;

use crate::language::tr;
use crate::process_tree::TreeKiller;
use crate::service::{AgentService, Event};

/// What each Linux may have, the most common first: systemd, a system without it (elogind), the two
/// main desktops, then caffeine. Each one holds the machine awake for as long as a command runs.
const LINUX_INHIBITORS: [&[&str]; 5] = [
    &[
        "systemd-inhibit",
        "--what=idle:sleep",
        "--who=Atlas",
        "--why=Agents at work",
    ],
    &[
        "elogind-inhibit",
        "--what=idle:sleep",
        "--who=Atlas",
        "--why=Agents at work",
    ],
    &[
        "gnome-session-inhibit",
        "--inhibit",
        "suspend:idle",
        "--reason",
        "Agents at work",
    ],
    &["kde-inhibit", "--power"],
    &["caffeinate"],
];

/// The commands that hold the machine awake until they are ended, tied to the daemon's process so
/// they end with it, even after a crash. macOS ships `caffeinate`; on Linux the command that runs is
/// one that waits for the daemon. Windows has none.
fn assertion_commands(pid: u32) -> Vec<Vec<String>> {
    if cfg!(target_os = "macos") {
        return vec![["caffeinate", "-i", "-w", &pid.to_string()].map(str::to_owned).to_vec()];
    }
    if cfg!(target_os = "linux") {
        return linux_commands(pid);
    }
    Vec::new()
}

fn linux_commands(pid: u32) -> Vec<Vec<String>> {
    let waiting = format!("--pid={pid}");
    let wait = ["tail", &waiting, "-f", "/dev/null"];
    LINUX_INHIBITORS
        .iter()
        .map(|inhibitor| inhibitor.iter().chain(&wait).map(|part| (*part).to_owned()).collect())
        .collect()
}

fn is_file(path: &Path) -> bool {
    path.metadata().is_ok_and(|metadata| metadata.is_file())
}

/// The first of `commands` whose program is in a folder of `path`, with where it is.
fn find_installed(commands: Vec<Vec<String>>, path: &str) -> Option<(PathBuf, Vec<String>)> {
    commands.into_iter().find_map(|command| {
        let program = std::env::split_paths(path)
            .map(|folder| folder.join(&command[0]))
            .find(|file| is_file(file))?;
        Some((program, command))
    })
}

/// Whether Atlas knows how to keep this kind of system awake.
pub fn is_supported() -> bool {
    !assertion_commands(0).is_empty()
}

/// The program that keeps this machine awake, none when none of those Atlas knows is on `path`.
pub fn installed_program(path: &str) -> Option<PathBuf> {
    find_installed(assertion_commands(0), path).map(|(program, _)| program)
}

/// Holds the machine awake from now on as the master chose: when he says so, or as long as something
/// runs.
pub fn keep_awake_as_chosen(service: AgentService) {
    let mut commands = assertion_commands(std::process::id());
    if commands.is_empty() {
        return;
    }
    let path = std::env::var("PATH").unwrap_or_default();
    // Without any of them, the first one says that it is missing.
    let command = match find_installed(commands.clone(), &path) {
        Some((_, command)) => command,
        None => commands.remove(0),
    };
    let mut assertion = Assertion::new(command);
    let mut events = service.subscribe();
    tokio::spawn(async move {
        let mut busy_threads: HashSet<Option<String>> = HashSet::new();
        loop {
            match service.should_keep_awake(!busy_threads.is_empty()) {
                Ok(is_wanted) => service.set_keeping_awake(assertion.hold(is_wanted)),
                Err(error) => tracing::warn!(
                    "{}",
                    tr!("maintien en éveil : {error}", "keeping the machine awake: {error}")
                ),
            }
            // Nothing else can change the answer.
            loop {
                match events.recv().await {
                    Ok(Event::Agent(_) | Event::Archived(_) | Event::Settings) => break,
                    Ok(Event::Activity(activity)) => {
                        if activity.is_busy {
                            busy_threads.insert(activity.channel_id);
                        } else {
                            busy_threads.remove(&activity.channel_id);
                        }
                        break;
                    }
                    Ok(_) => {}
                    // The end of a thread may be among what was missed: none must hold for ever.
                    Err(RecvError::Lagged(_)) => {
                        busy_threads.clear();
                        break;
                    }
                    Err(RecvError::Closed) => return,
                }
            }
        }
    });
}

/// A command that holds a power assertion as long as it runs.
struct Assertion {
    command: Vec<String>,
    running: Option<(Child, TreeKiller)>,
    /// The command is not installed: asked again at each change, it would only fail again.
    is_missing: bool,
}

impl Assertion {
    fn new(command: Vec<String>) -> Self {
        Self {
            command,
            running: None,
            is_missing: false,
        }
    }

    /// Starts the command when it is wanted and not running, a run that ended by itself included;
    /// ends it when it is no longer wanted. Returns whether it runs now.
    fn hold(&mut self, is_wanted: bool) -> bool {
        if let Some((child, killer)) = &mut self.running
            && !matches!(child.try_wait(), Ok(None))
        {
            killer.disarm();
            self.running = None;
        }
        match (is_wanted, self.running.is_some()) {
            (true, false) => self.start(),
            (false, true) => self.release(),
            _ => {}
        }
        self.running.is_some()
    }

    fn start(&mut self) {
        if self.is_missing {
            return;
        }
        let Some((program, arguments)) = self.command.split_first() else {
            return;
        };
        let mut command = Command::new(program);
        command
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // Its own group, ended as one: on Linux it runs the command that waits.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        match command.spawn() {
            Ok(child) => {
                let killer = TreeKiller::new(Some(child.id()));
                self.running = Some((child, killer));
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                self.is_missing = true;
                tracing::info!(
                    "{}",
                    tr!(
                        "{program} n'est pas installé : la machine peut se mettre en veille pendant que les agents travaillent",
                        "{program} is not installed: the machine may sleep while the agents work"
                    )
                );
            }
            Err(error) => tracing::warn!("{}", tr!("{program} : {error}", "{program}: {error}")),
        }
    }

    fn release(&mut self) {
        if let Some((mut child, killer)) = self.running.take() {
            drop(killer);
            let _ = child.wait();
        }
    }
}

impl Drop for Assertion {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sleeping() -> Assertion {
        Assertion::new(vec!["sleep".to_owned(), "30".to_owned()])
    }

    fn running_pid(assertion: &mut Assertion) -> Option<u32> {
        let (child, _) = assertion.running.as_mut()?;
        matches!(child.try_wait(), Ok(None)).then(|| child.id())
    }

    fn is_alive(pid: u32) -> bool {
        Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(Stdio::null())
            .status()
            .expect("kill -0")
            .success()
    }

    #[test]
    fn runs_the_command_only_while_it_is_wanted() {
        let mut assertion = sleeping();
        assert!(!assertion.hold(false));
        assert!(assertion.hold(true));
        let first = running_pid(&mut assertion).expect("started");
        assert!(assertion.hold(true));
        assert_eq!(running_pid(&mut assertion), Some(first));
        assert!(!assertion.hold(false));
        assert!(!is_alive(first));
    }

    #[test]
    fn starts_the_command_again_when_it_ended_by_itself() {
        let mut assertion = sleeping();
        assertion.hold(true);
        let first = running_pid(&mut assertion).expect("started");
        let (child, _) = assertion.running.as_mut().expect("child");
        child.kill().expect("kill");
        child.wait().expect("wait");
        assert!(assertion.hold(true));
        assert_ne!(running_pid(&mut assertion), Some(first));
    }

    #[test]
    fn ends_what_the_command_started_with_it() {
        let mut assertion = Assertion::new(
            ["sh", "-c", "sleep 30 & echo $! > \"$0\"; wait"]
                .iter()
                .map(|part| (*part).to_owned())
                .collect(),
        );
        let dir = tempfile::tempdir().expect("dir");
        let pid_file = dir.path().join("pid");
        assertion.command.push(pid_file.to_string_lossy().into_owned());
        assertion.hold(true);
        let started = std::time::Instant::now();
        while std::fs::read_to_string(&pid_file).map_or(true, |pid| pid.trim().is_empty()) {
            assert!(started.elapsed().as_secs() < 5, "the child never started");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let grandchild: u32 = std::fs::read_to_string(&pid_file)
            .expect("pid")
            .trim()
            .parse()
            .expect("number");
        drop(assertion);
        let started = std::time::Instant::now();
        while is_alive(grandchild) {
            assert!(
                started.elapsed().as_secs() < 5,
                "sleep {grandchild} outlived the assertion"
            );
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[test]
    fn stops_asking_for_a_command_that_is_not_installed() {
        let mut assertion = Assertion::new(vec!["atlas-no-such-caffeinate".to_owned()]);
        assert!(!assertion.hold(true));
        assert!(assertion.is_missing);
        assert!(!assertion.hold(true));
    }

    #[test]
    fn ties_the_command_to_the_daemon_where_there_is_one() {
        let commands = assertion_commands(4242);
        assert!(!commands.is_empty(), "a command on macOS and Linux");
        for command in commands.into_iter().chain(linux_commands(4242)) {
            assert!(command.iter().any(|part| part.contains("4242")), "{command:?}");
        }
    }

    #[test]
    fn takes_the_first_command_of_the_system_that_is_installed() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().to_string_lossy().into_owned();
        let found = || find_installed(linux_commands(1), &path).map(|(_, command)| command[0].clone());
        assert_eq!(found(), None);
        std::fs::write(dir.path().join("caffeinate"), "").expect("caffeinate");
        assert_eq!(found().as_deref(), Some("caffeinate"));
        std::fs::write(dir.path().join("systemd-inhibit"), "").expect("systemd-inhibit");
        assert_eq!(found().as_deref(), Some("systemd-inhibit"));
    }
}
