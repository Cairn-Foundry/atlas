// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! How the desktop shell starts the Atlas daemon of this machine.
//!
//! The daemon is a process of its own, detached from the shell: closing the window, or quitting
//! the shell, leaves the agents at work. Only an explicit stop ends it.

use std::fs::OpenOptions;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const READY_POLL_INTERVAL: Duration = Duration::from_millis(250);
const LOG_FILE: &str = "daemon.log";
/// Path of the daemon to start instead of the one shipped next to the shell, for development.
const DAEMON_BINARY_VARIABLE: &str = "ATLAS_DAEMON_BIN";
/// A login shell slower than this is left out: the daemon starts with the path the shell was given.
#[cfg(unix)]
const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_secs(5);
/// Around the path a login shell prints, so what its startup files print themselves is left out.
#[cfg(unix)]
const PATH_MARKER: &str = "__ATLAS_PATH__";

/// What an AppImage tells the application it starts. The agents would inherit it, and their zsh run
/// every command under the name in ARGV0.
#[cfg(target_os = "linux")]
const APPIMAGE_VARIABLES: [&str; 4] = ["APPDIR", "APPIMAGE", "ARGV0", "OWD"];

pub fn log_path(home: &Path) -> PathBuf {
    home.join(LOG_FILE)
}

/// The daemon shipped with the client: every package installs it next to the application's executable.
pub fn daemon_binary() -> io::Result<PathBuf> {
    if let Some(path) = std::env::var_os(DAEMON_BINARY_VARIABLE) {
        return Ok(PathBuf::from(path));
    }
    Ok(shipped_beside(&std::env::current_exe()?))
}

fn shipped_beside(shell: &Path) -> PathBuf {
    let stem = atlas_link::CHANNEL.daemon_binary_stem();
    shell.with_file_name(format!("{stem}{}", std::env::consts::EXE_SUFFIX))
}

/// Starts the daemon in a session of its own, its output appended to `daemon.log`: it outlives the shell.
pub fn spawn_detached(binary: &Path, home: &Path) -> io::Result<Child> {
    std::fs::create_dir_all(home)?;
    let log = OpenOptions::new().create(true).append(true).open(log_path(home))?;
    let mut command = Command::new(binary);
    #[cfg(unix)]
    if let Some(path) = login_shell_path() {
        command.env("PATH", merged_path(&path, &std::env::var("PATH").unwrap_or_default()));
    }
    command
        .env("ATLAS_HOME", home)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    #[cfg(target_os = "linux")]
    for variable in APPIMAGE_VARIABLES {
        command.env_remove(variable);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe and touches nothing of the parent's memory.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A console without a window rather than none: detached, the daemon would hand every
        // console program it starts (git, cmd.exe, claude) a visible window of its own, while a
        // hidden console is inherited by them.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }
    command
        .spawn()
        .map_err(|error| io::Error::new(error.kind(), format!("{} : {error}", binary.display())))
}

/// The path of the master's interactive login shell. Started from the Finder or a desktop menu, the
/// shell gets the bare path of the session (`/usr/bin:/bin:...`), where neither Claude Code nor the
/// forge CLIs are, while the master's terminal finds them.
#[cfg(unix)]
fn login_shell_path() -> Option<String> {
    let shell = std::env::var_os("SHELL").filter(|shell| !shell.is_empty())?;
    let mut child = Command::new(shell)
        .args(["-i", "-l", "-c", &print_path_script()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + LOGIN_SHELL_TIMEOUT;
    while child.try_wait().ok()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut output = String::new();
    io::Read::read_to_string(&mut child.stdout.take()?, &mut output).ok()?;
    path_between_markers(&output)
}

/// Braces end the variable's name: `$PATH__ATLAS_PATH__` would be read as one, unset, variable.
#[cfg(unix)]
fn print_path_script() -> String {
    format!("printf '%s' \"{PATH_MARKER}${{PATH}}{PATH_MARKER}\"")
}

#[cfg(unix)]
fn path_between_markers(output: &str) -> Option<String> {
    let (_, rest) = output.split_once(PATH_MARKER)?;
    let (path, _) = rest.split_once(PATH_MARKER)?;
    (!path.is_empty()).then(|| path.to_owned())
}

/// The login shell's entries first, then those of `current` it lacks.
#[cfg(unix)]
fn merged_path(login: &str, current: &str) -> String {
    let mut entries: Vec<&str> = Vec::new();
    for entry in login.split(':').chain(current.split(':')) {
        if !entry.is_empty() && !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    entries.join(":")
}

/// Waits for the daemon to answer; false when `daemon` died or `timeout` passed first.
pub fn wait_until_running(port: u16, daemon: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if atlas_link::is_running(port) {
            return true;
        }
        if matches!(daemon.try_wait(), Ok(Some(_))) {
            return false;
        }
        std::thread::sleep(READY_POLL_INTERVAL);
    }
    false
}

/// Waits for the daemon to be gone; false when it still answers once `timeout` has passed.
pub fn wait_until_stopped(port: u16, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if !atlas_link::is_running(port) {
            return true;
        }
        std::thread::sleep(READY_POLL_INTERVAL);
    }
    false
}

/// What the shell does about the daemon it finds, or not, when it needs one.
#[derive(Debug, PartialEq, Eq)]
pub enum StartupPlan {
    /// The daemon that runs is the one this shell ships.
    Reuse,
    /// Nothing runs.
    Start,
    /// A daemon of another version runs, left by the application before its update: its API may
    /// not be the one this page speaks.
    Replace,
}

pub fn startup_for(running_version: Option<&str>, shipped_version: &str) -> StartupPlan {
    match running_version {
        None => StartupPlan::Start,
        Some(version) if version == shipped_version => StartupPlan::Reuse,
        Some(_) => StartupPlan::Replace,
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpListener};

    use super::*;

    /// Answers every health check on a free port the way a daemon does, until the test ends.
    fn serve_health() -> u16 {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let port = listener.local_addr().expect("address").port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut request = [0_u8; 1024];
                let _ = stream.read(&mut request);
                let body = r#"{"name":"atlas","version":"0.1.0"}"#;
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        port
    }

    fn free_port() -> u16 {
        TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .expect("bind")
            .local_addr()
            .expect("address")
            .port()
    }

    #[test]
    fn reuses_the_shipped_daemon_starts_a_missing_one_and_replaces_another_version() {
        assert_eq!(startup_for(Some("0.1.0"), "0.1.0"), StartupPlan::Reuse);
        assert_eq!(startup_for(None, "0.1.0"), StartupPlan::Start);
        assert_eq!(startup_for(Some("0.0.9"), "0.1.0"), StartupPlan::Replace);
        assert_eq!(startup_for(Some(""), "0.1.0"), StartupPlan::Replace);
    }

    #[test]
    fn starts_the_daemon_with_its_home_and_its_output_in_the_log() {
        let home = tempfile::tempdir().expect("home");
        let binary = home.path().join("daemon");
        std::fs::write(&binary, "#!/bin/sh\necho \"home=$ATLAS_HOME\"\n").expect("script");
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
        let workspace = home.path().join("atlas");
        // A test forking on another thread while the script was open for writing holds it open
        // until its exec, and Linux refuses to run a file open for writing: the next try finds it closed.
        let mut attempts = 0;
        let mut child = loop {
            match spawn_detached(&binary, &workspace) {
                Err(error) if error.kind() == io::ErrorKind::ExecutableFileBusy && attempts < 50 => {
                    attempts += 1;
                    std::thread::sleep(Duration::from_millis(20));
                }
                spawned => break spawned.expect("spawn"),
            }
        };
        assert!(child.wait().expect("wait").success());
        assert_eq!(
            std::fs::read_to_string(log_path(&workspace)).expect("log"),
            format!("home={}\n", workspace.display())
        );
    }

    #[test]
    fn keeps_the_login_path_first_and_the_entries_it_lacks() {
        assert_eq!(
            merged_path("/opt/homebrew/bin:/usr/bin", "/usr/bin:/bin:"),
            "/opt/homebrew/bin:/usr/bin:/bin"
        );
    }

    #[test]
    fn reads_the_path_between_the_markers_only() {
        let output = format!("welcome\n{PATH_MARKER}/a:/b{PATH_MARKER}bye");
        assert_eq!(path_between_markers(&output).as_deref(), Some("/a:/b"));
        assert_eq!(path_between_markers("no marker"), None);
        assert_eq!(path_between_markers(&format!("{PATH_MARKER}{PATH_MARKER}")), None);
    }

    #[test]
    fn the_shell_prints_its_path_between_the_markers() {
        let output = Command::new("/bin/sh")
            .args(["-c", &print_path_script()])
            .env("PATH", "/a:/b")
            .output()
            .expect("sh");
        let output = String::from_utf8_lossy(&output.stdout);
        assert_eq!(path_between_markers(&output).as_deref(), Some("/a:/b"));
    }

    #[test]
    fn looks_for_the_daemon_of_its_channel_next_to_the_shell() {
        let stem = atlas_link::CHANNEL.daemon_binary_stem();
        let expected = format!("{stem}{}", std::env::consts::EXE_SUFFIX);
        assert_eq!(
            shipped_beside(Path::new("/opt/app/shell")),
            Path::new("/opt/app").join(expected)
        );
    }

    #[test]
    fn names_the_daemon_it_could_not_start() {
        let home = tempfile::tempdir().expect("home");
        let missing = home.path().join("nowhere");
        let error = spawn_detached(&missing, home.path()).expect_err("error");
        assert!(error.to_string().starts_with(&missing.display().to_string()), "{error}");
    }

    #[test]
    fn waits_for_the_daemon_to_answer_and_gives_up_as_soon_as_it_dies() {
        let mut alive = Command::new("sleep").arg("5").spawn().expect("sleep");
        assert!(wait_until_running(serve_health(), &mut alive, Duration::from_secs(5)));
        alive.kill().expect("kill");
        alive.wait().expect("wait");

        let mut dead = Command::new("true").spawn().expect("true");
        let started = Instant::now();
        assert!(!wait_until_running(free_port(), &mut dead, Duration::from_secs(30)));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn tells_a_daemon_that_stopped_from_one_that_still_answers() {
        assert!(wait_until_stopped(free_port(), Duration::from_secs(5)));
        assert!(!wait_until_stopped(serve_health(), Duration::from_millis(300)));
    }
}
