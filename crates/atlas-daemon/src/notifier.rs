// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! Native notifications: how the master learns that an agent needs him while Atlas is out of sight.

use crate::language::tr;

pub trait Notifier: Send + Sync {
    fn notify(&self, title: &str, body: &str);
}

pub struct OsNotifier;

#[cfg(target_os = "linux")]
impl Notifier for OsNotifier {
    fn notify(&self, title: &str, body: &str) {
        let mut command = std::process::Command::new("notify-send");
        // `--` ends the options: a body opening on a dash, as a list item does, is still a text.
        command.args(["--app-name=Atlas", "--", title, body]);
        spawn_reaped(command);
    }
}

/// Constant: the texts reach it as arguments, so nothing an agent writes is ever read as AppleScript.
#[cfg(target_os = "macos")]
const NOTIFICATION_SCRIPT: &str = "on run argv
    display notification (item 2 of argv) with title (item 1 of argv)
end run";

#[cfg(target_os = "macos")]
fn osascript(script: &str, title: &str, body: &str) -> std::process::Command {
    let mut command = std::process::Command::new("/usr/bin/osascript");
    // `--` ends the options: without it a text such as `-e` would be run as a line of script.
    command.args(["-e", script, "--", title, body]);
    command
}

#[cfg(target_os = "macos")]
impl Notifier for OsNotifier {
    // Through another process: the daemon lives in the bundle of the application, so once it loads
    // AppKit itself macOS gives it a second Atlas icon in the Dock.
    fn notify(&self, title: &str, body: &str) {
        spawn_reaped(osascript(NOTIFICATION_SCRIPT, title, body));
    }
}

/// Reaped on a thread of its own, so a slow notification server never holds the factory back.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn spawn_reaped(mut command: std::process::Command) -> Option<std::thread::JoinHandle<()>> {
    use std::process::Stdio;

    match command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => Some(std::thread::spawn(move || {
            if let Some(warning) = failure(child.wait()) {
                tracing::warn!("{warning}");
            }
        })),
        Err(error) => {
            tracing::warn!(
                "{}",
                tr!("notification impossible : {error}", "notification failed: {error}")
            );
            None
        }
    }
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn failure(waited: std::io::Result<std::process::ExitStatus>) -> Option<String> {
    match waited {
        Ok(status) if status.success() => None,
        Ok(status) => Some(tr!("notification refusée : {status}", "notification refused: {status}")),
        Err(error) => Some(tr!("notification impossible : {error}", "notification failed: {error}")),
    }
}

#[cfg(windows)]
impl Notifier for OsNotifier {
    fn notify(&self, title: &str, body: &str) {
        let (title, body) = (title.to_owned(), body.to_owned());
        // On a thread of its own: a slow delivery would hold the factory back at every warning.
        std::thread::spawn(move || {
            if let Err(error) = notify_rust::Notification::new()
                .appname(atlas_link::CHANNEL.app_name())
                .summary(&title)
                .body(&body)
                .show()
            {
                tracing::warn!(
                    "{}",
                    tr!("notification impossible : {error}", "notification failed: {error}")
                );
            }
        });
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use std::process::Command;

    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_slow_notification_does_not_hold_the_caller_and_is_reaped() {
        let reaper = spawn_reaped(shell("sleep 1")).expect("spawned");
        assert!(!reaper.is_finished());
        reaper.join().expect("reaped");
    }

    #[test]
    fn a_program_that_cannot_start_leaves_nothing_to_reap() {
        assert!(spawn_reaped(Command::new("/nonexistent/atlas-notifier")).is_none());
    }

    #[test]
    fn only_a_failed_exit_is_worth_a_warning() {
        assert_eq!(failure(shell("exit 0").status()), None);
        assert!(failure(shell("exit 3").status()).expect("warning").contains('3'));
        assert!(
            failure(Err(std::io::Error::other("gone")))
                .expect("warning")
                .contains("gone")
        );
    }

    /// No argument can carry a NUL byte: the notification is dropped, the factory goes on.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_text_with_a_nul_byte_starts_nothing() {
        assert!(spawn_reaped(osascript(NOTIFICATION_SCRIPT, "title", "a\0b")).is_none());
    }

    /// Runs the real `osascript` with a script that prints what it receives: nothing is shown.
    #[cfg(target_os = "macos")]
    #[test]
    fn osascript_receives_the_texts_as_plain_arguments() {
        let echo = "on run argv
    return (count of argv as text) & \"|\" & item 1 of argv & \"|\" & item 2 of argv
end run";
        let hostile = [
            ("-e", "return \"injected\""),
            ("-i", "-"),
            ("", ""),
            ("--", "- a list item"),
            ("a \"quote\" and a \\ backslash", "first line\nsecond line"),
            ("\" & (do shell script \"false\") & \"", "accents: é à ç"),
        ];
        for (title, body) in hostile {
            let output = osascript(echo, title, body).output().expect("osascript");
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(String::from_utf8_lossy(&output.stdout), format!("2|{title}|{body}\n"));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_notification_script_compiles() {
        let folder = tempfile::tempdir().expect("folder");
        let compiled = Command::new("/usr/bin/osacompile")
            .arg("-o")
            .arg(folder.path().join("notification.scpt"))
            .args(["-e", NOTIFICATION_SCRIPT])
            .status()
            .expect("osacompile");
        assert!(compiled.success());
    }
}
