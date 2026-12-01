// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The command-line tools of the machine Atlas relies on: how it runs them, and whether each one is ready.

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::process::{Output, Stdio};
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::contract::{ToolId, ToolState, ToolView};
use crate::language::tr;
use crate::process_tree::in_own_group;

/// A check that has not answered by then waits for the network or a login: the tool is reported as it is.
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// Runs a tool with `environment` only and returns its output, whatever its exit status; fails when the
/// tool cannot be started or does not answer within `timeout`.
pub(crate) async fn run_tool(
    environment: &[(String, String)],
    program: &str,
    args: &[&str],
    stdin: Option<String>,
    timeout: Duration,
) -> Result<Output, String> {
    let resolved = foundry_pty::resolve_command(
        program,
        environment.iter().map(|(key, value)| (key.as_str(), value.as_str())),
    );
    let mut command = Command::new(&resolved.file);
    let spawned = in_own_group(&mut command)
        .args(&resolved.prefix)
        .args(args)
        .env_clear()
        .envs(environment.iter().cloned())
        // Never a prompt nobody would see: a tool that needs a login fails instead.
        .env("GH_PROMPT_DISABLED", "1")
        .env("GLAB_NO_PROMPT", "1")
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let mut child = spawned.map_err(|error| {
        tr!(
            "{program} introuvable ou impossible à lancer : {error}",
            "{program} not found or could not be started: {error}"
        )
    })?;
    if let (Some(text), Some(mut input)) = (stdin, child.stdin.take()) {
        input
            .write_all(text.as_bytes())
            .await
            .map_err(|error| tr!("{program} : {error}", "{program}: {error}"))?;
    }
    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| tr!("{program} ne répond pas", "{program} does not answer"))?
        .map_err(|error| tr!("{program} : {error}", "{program}: {error}"))?;
    // A bare name found on no path is handed to cmd.exe on Windows as it is, which starts and fails:
    // the tool is missing, not failing. Its exit status is no sign of that, since `call` turns the
    // 9009 of an unknown command into 1, the status of a forge CLI that is signed out.
    let is_unresolved_name =
        resolved.prefix.last().is_some_and(|file| file == program) && !program.contains(['.', '/', '\\']);
    if is_unresolved_name && !output.status.success() {
        return Err(tr!("{program} introuvable", "{program} not found"));
    }
    Ok(output)
}

/// The first line a tool printed, on its error output first: where tools explain a failure.
pub(crate) fn first_line(output: &Output) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    [stderr.trim(), stdout.trim()]
        .into_iter()
        .find(|text| !text.is_empty())
        .unwrap_or_default()
        .lines()
        .next()
        .unwrap_or_default()
        .to_owned()
}

pub type ToolsFuture = Pin<Box<dyn Future<Output = Vec<ToolView>> + Send>>;

/// What the settings show of the machine. The real one runs the tools; the tests hand a fake.
pub trait ToolsProbe: Send + Sync {
    fn check(&self) -> ToolsFuture;
}

/// The tools of the machine, run with the environment the agents get.
pub struct MachineTools {
    pub environment: Vec<(String, String)>,
    pub claude_command: String,
}

impl ToolsProbe for MachineTools {
    fn check(&self) -> ToolsFuture {
        let environment = self.environment.clone();
        let claude_command = self.claude_command.clone();
        Box::pin(async move {
            let (claude, gh, glab) = tokio::join!(
                check_claude(&environment, &claude_command),
                check_forge(&environment, ToolId::Gh, "gh"),
                check_forge(&environment, ToolId::Glab, "glab"),
            );
            vec![claude, check_caffeinate(&environment), gh, glab]
        })
    }
}

fn view(id: ToolId, state: ToolState, detail: Option<String>) -> ToolView {
    ToolView { id, state, detail }
}

async fn check_claude(environment: &[(String, String)], command: &str) -> ToolView {
    match run_tool(environment, command, &["--version"], None, CHECK_TIMEOUT).await {
        Ok(output) if output.status.success() => {
            let stdout = String::from_utf8_lossy(&output.stdout);
            let version = stdout.lines().next().unwrap_or_default().trim().to_owned();
            view(
                ToolId::Claude,
                ToolState::Ready,
                Some(version).filter(|text| !text.is_empty()),
            )
        }
        Ok(output) => view(ToolId::Claude, ToolState::Unavailable, Some(first_line(&output))),
        Err(error) => view(ToolId::Claude, ToolState::Unavailable, Some(error)),
    }
}

/// `caffeinate` only says it exists by being on the path: started, it would hold the machine awake.
fn check_caffeinate(environment: &[(String, String)]) -> ToolView {
    if !cfg!(any(target_os = "macos", target_os = "linux")) {
        return view(ToolId::Caffeinate, ToolState::Unsupported, None);
    }
    let path = environment
        .iter()
        .find(|(key, _)| key == "PATH")
        .map(|(_, value)| value.as_str())
        .unwrap_or_default();
    match std::env::split_paths(path)
        .map(|folder| folder.join("caffeinate"))
        .find(|file| is_file(file))
    {
        Some(file) => view(
            ToolId::Caffeinate,
            ToolState::Ready,
            Some(file.to_string_lossy().into_owned()),
        ),
        None => view(ToolId::Caffeinate, ToolState::Unavailable, None),
    }
}

fn is_file(path: &Path) -> bool {
    path.metadata().is_ok_and(|metadata| metadata.is_file())
}

/// A forge tool is ready once it is signed in to a host; it lists the hosts and accounts it holds.
async fn check_forge(environment: &[(String, String)], id: ToolId, program: &str) -> ToolView {
    match run_tool(environment, program, &["auth", "status"], None, CHECK_TIMEOUT).await {
        Ok(output) => {
            let text = format!(
                "{}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let accounts = signed_in_accounts(&text);
            if accounts.is_empty() {
                let detail = Some(first_line(&output)).filter(|line| !line.is_empty());
                view(id, ToolState::SignedOut, detail)
            } else {
                view(id, ToolState::Ready, Some(accounts.join(", ")))
            }
        }
        Err(error) => view(id, ToolState::Unavailable, Some(error)),
    }
}

/// `host (account)` for each line `Logged in to <host> account <name>` (gh) or `... as <name>` (glab).
fn signed_in_accounts(status: &str) -> Vec<String> {
    status
        .lines()
        .filter_map(|line| {
            let rest = line.split_once("Logged in to ")?.1;
            let mut words = rest.split_whitespace();
            let host = words.next()?;
            let account = match words.next() {
                Some("account" | "as") => words.next(),
                _ => None,
            };
            Some(match account {
                Some(account) => format!("{host} ({account})"),
                None => host.to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_accounts_of_gh_and_glab() {
        let gh = "github.com\n  \u{2713} Logged in to github.com account octocat (keyring)\n  - Active account: true\n";
        assert_eq!(signed_in_accounts(gh), ["github.com (octocat)"]);
        let glab = "gitlab.com\n  \u{2713} Logged in to gitlab.com as octocat (keyring)\n\
                    gitlab.example.org\n  x gitlab.example.org: api call failed\n\
                    self.example.org\n  \u{2713} Logged in to self.example.org as other (keyring)\n";
        assert_eq!(
            signed_in_accounts(glab),
            ["gitlab.com (octocat)", "self.example.org (other)"]
        );
        assert!(signed_in_accounts("You are not logged into any GitHub hosts.").is_empty());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_tool_never_gets_a_prompt() {
        let environment = vec![("PATH".to_owned(), std::env::var("PATH").unwrap_or_default())];
        let script = r#"printf '%s|%s|%s' "$GH_PROMPT_DISABLED" "$GLAB_NO_PROMPT" "${NO_PROMPT-unset}""#;
        let output = run_tool(&environment, "sh", &["-c", script], None, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&output.stdout), "1|1|unset");
    }

    #[tokio::test]
    async fn a_tool_off_the_path_is_unavailable() {
        let tools = MachineTools {
            environment: vec![("PATH".to_owned(), String::new())],
            claude_command: "atlas-no-such-claude".to_owned(),
        }
        .check()
        .await;
        let states: Vec<(ToolId, ToolState)> = tools.iter().map(|tool| (tool.id, tool.state)).collect();
        let caffeinate = if cfg!(any(target_os = "macos", target_os = "linux")) {
            ToolState::Unavailable
        } else {
            ToolState::Unsupported
        };
        assert_eq!(
            states,
            [
                (ToolId::Claude, ToolState::Unavailable),
                (ToolId::Caffeinate, caffeinate),
                (ToolId::Gh, ToolState::Unavailable),
                (ToolId::Glab, ToolState::Unavailable),
            ]
        );
    }
}
