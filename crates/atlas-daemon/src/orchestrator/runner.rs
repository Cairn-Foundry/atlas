// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! One run of the orchestrator model: the files its session reads, the command, and what it printed.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use super::{MAIN_THREAD, RunScope};
use crate::catalogue::LiveCatalogue;
use crate::claude::{claude_env, process_env, write_atlas_mcp_config, write_orchestrator_settings};
use crate::config::AtlasConfig;
use crate::contract::StepUsage;
use crate::error::Result;
use crate::files::write_whole;
use crate::language::tr;
use crate::orchestrator_prompt::build_orchestrator_prompt;
use crate::process_tree::{TreeKiller, in_own_group};
use crate::session_link::{
    AGENT_VARIABLE, CHANNEL_MCP, MAIN_THREAD_MCP, ORCHESTRATOR_MCP, SESSION_VARIABLE, THREAD_VARIABLE, TOKEN_VARIABLE,
    URL_VARIABLE,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeRun {
    pub prompt: String,
    pub resume_id: Option<String>,
    pub scope: RunScope,
    pub model: String,
    /// What the session is there for and how the master wants it to speak, part of its system prompt.
    pub role: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClaudeResult {
    pub text: String,
    pub session_id: Option<String>,
    pub is_error: bool,
    /// Tokens of the whole run, every turn added up; absent when the runner cannot tell.
    pub usage: Option<StepUsage>,
    pub turns: Option<u32>,
    pub duration_ms: Option<u64>,
}

type RunFuture = Pin<Box<dyn Future<Output = std::result::Result<ClaudeResult, String>> + Send>>;

/// Runs the orchestrator model on one prompt; the error is why the run could not be read.
pub type ClaudeRunner = Arc<dyn Fn(ClaudeRun) -> RunFuture + Send + Sync>;

#[derive(Debug, Default, Deserialize)]
struct RawUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RawResult {
    /// `result` on the line that ends a run; another one means the run was cut before it.
    #[serde(rename = "type")]
    kind: Option<String>,
    result: Option<String>,
    session_id: Option<String>,
    is_error: Option<bool>,
    num_turns: Option<u32>,
    duration_ms: Option<u64>,
    usage: Option<RawUsage>,
}

/// One line of `--output-format stream-json`, as far as an answer goes.
#[derive(Debug, Deserialize)]
struct RawTurn {
    message: RawMessage,
    /// Set on what a subagent of the session says, which is not said to the master.
    parent_tool_use_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawMessage {
    content: Vec<RawBlock>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum RawBlock {
    Text {
        text: String,
    },
    ToolUse {
        name: String,
    },
    #[serde(other)]
    Other,
}

/// What the session said before its last message, and whether it then only offered replies.
struct EarlierText {
    text: String,
    is_answer: bool,
}

/// From this length, a text said before a tool call is taken for an answer, not for a word on what
/// the session is doing.
const ANSWER_MIN_CHARS: usize = 200;

/// The answer of a run. A session may write it before its last tool call, then close with a few
/// words that point back to it: `claude` only gives these words as its result.
fn whole_answer(earlier: &[EarlierText], last: &str) -> String {
    let last = last.trim();
    let length = |text: &str| text.chars().count();
    let has_nothing_to_add = last == super::NOTHING_TO_ADD;
    let is_kept = |said: &&EarlierText| {
        let is_long = length(&said.text) >= ANSWER_MIN_CHARS && length(&said.text) >= 2 * length(last);
        length(&said.text) > length(last) && (said.is_answer || (is_long && !has_nothing_to_add))
    };
    match earlier.iter().rev().find(is_kept) {
        Some(said) if has_nothing_to_add || last.is_empty() || said.text.contains(last) => said.text.clone(),
        Some(said) => format!("{}\n\n{last}", said.text),
        None => last.to_owned(),
    }
}

/// What the lines of a run say before its result, in order.
fn earlier_texts(stdout: &str) -> Vec<EarlierText> {
    let blocks = stdout
        .lines()
        .filter(|line| line.contains("\"assistant\""))
        .filter_map(|line| serde_json::from_str::<RawTurn>(line).ok())
        .filter(|turn| turn.parent_tool_use_id.is_none())
        .flat_map(|turn| turn.message.content);
    let mut said: Vec<EarlierText> = Vec::new();
    let mut is_after_text = false;
    for block in blocks {
        match block {
            RawBlock::Text { text } if !text.trim().is_empty() => {
                said.push(EarlierText {
                    text: text.trim().to_owned(),
                    is_answer: false,
                });
                is_after_text = true;
            }
            RawBlock::ToolUse { name } => {
                if let Some(last) = said.last_mut().filter(|_| is_after_text) {
                    last.is_answer = name.ends_with("suggest_replies");
                }
                is_after_text = false;
            }
            _ => {}
        }
    }
    // The last text is the result itself, unless a tool call came after it.
    if is_after_text {
        said.pop();
    }
    said
}

/// What `claude -p --output-format stream-json` printed, as a result; none when it has none.
pub(super) fn parse_claude_output(stdout: &str, has_succeeded: bool) -> Option<ClaudeResult> {
    let raw: RawResult = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .and_then(|line| serde_json::from_str(line).ok())
        .filter(|raw: &RawResult| raw.kind.as_deref().is_none_or(|kind| kind == "result"))?;
    Some(ClaudeResult {
        text: whole_answer(&earlier_texts(stdout), &raw.result.unwrap_or_default()),
        session_id: raw.session_id,
        is_error: raw.is_error.unwrap_or(!has_succeeded),
        usage: raw.usage.map(|usage| StepUsage {
            input_tokens: usage.input_tokens.unwrap_or(0),
            output_tokens: usage.output_tokens.unwrap_or(0),
            cache_read_tokens: usage.cache_read_input_tokens.unwrap_or(0),
            cache_write_tokens: usage.cache_creation_input_tokens.unwrap_or(0),
        }),
        turns: raw.num_turns,
        duration_ms: raw.duration_ms,
    })
}

/// How the sessions of the orchestrator reach the daemon.
#[derive(Clone)]
pub struct RunnerLink {
    pub daemon_url: String,
    /// The limited secret of these sessions, never the one of the master.
    pub token: String,
    /// Executable whose `hook` command holds their sensitive actions.
    pub hook_executable: String,
}

struct Runner {
    command: String,
    home: PathBuf,
    dir: PathBuf,
    link: RunnerLink,
    catalogue: LiveCatalogue,
}

/// The files one run is started with.
struct RunFiles {
    system_prompt: String,
    /// None for a run that has no tool.
    tools: Option<ToolFiles>,
}

struct ToolFiles {
    mcp_config: String,
    settings: String,
    /// It only reads: no command, no page of the web, none of the MCP servers of the master.
    is_reader: bool,
}

impl Runner {
    /// Writes what the session of a run reads as it starts. Each thread has files of its own: two
    /// of them may start at once.
    fn write_files(&self, run: &ClaudeRun) -> Result<RunFiles> {
        let url = &self.link.daemon_url;
        let text = |path: PathBuf| path.to_string_lossy().into_owned();
        let (dir, endpoint) = match &run.scope {
            RunScope::Digest | RunScope::Naming | RunScope::News => {
                let dir = self.dir.join(match &run.scope {
                    RunScope::Digest => "digest",
                    RunScope::Naming => "naming",
                    _ => "news",
                });
                std::fs::create_dir_all(&dir)?;
                let system_prompt = dir.join("system-prompt.md");
                write_whole(&system_prompt, &run.role)?;
                return Ok(RunFiles {
                    system_prompt: text(system_prompt),
                    tools: None,
                });
            }
            RunScope::Approval => (self.dir.join("approval"), format!("{url}{ORCHESTRATOR_MCP}")),
            RunScope::Errand { .. } => (self.dir.join("errand"), format!("{url}{ORCHESTRATOR_MCP}")),
            RunScope::Thread(None) => (self.dir.join(MAIN_THREAD), format!("{url}{MAIN_THREAD_MCP}")),
            RunScope::Thread(Some(id)) | RunScope::Discussion(id) => {
                (self.dir.join("channels").join(id), format!("{url}{CHANNEL_MCP}{id}"))
            }
        };
        std::fs::create_dir_all(&dir)?;
        let (mcp_config, system_prompt, settings) = (
            dir.join("mcp.json"),
            dir.join("system-prompt.md"),
            dir.join("settings.json"),
        );
        write_atlas_mcp_config(&mcp_config, &endpoint, &self.link.token)?;
        let is_reader = matches!(run.scope, RunScope::Discussion(_));
        let role = if is_reader {
            run.role.clone()
        } else {
            build_orchestrator_prompt(self.catalogue.current().values(), &run.role)
        };
        // Two validations may start at once: the file changes in one step.
        write_whole(&system_prompt, role)?;
        write_orchestrator_settings(&settings, &self.link.hook_executable, &self.home)?;
        Ok(RunFiles {
            system_prompt: text(system_prompt),
            tools: Some(ToolFiles {
                mcp_config: text(mcp_config),
                settings: text(settings),
                is_reader,
            }),
        })
    }
}

async fn run_claude(runner: &Runner, run: ClaudeRun) -> std::result::Result<ClaudeResult, String> {
    let command = runner.command.as_str();
    let files = runner.write_files(&run).map_err(|error| {
        tr!(
            "préparation de l'orchestrateur : {error}",
            "preparing the orchestrator: {error}"
        )
    })?;
    let thread = match &run.scope {
        RunScope::Thread(Some(id)) | RunScope::Discussion(id) => id.as_str(),
        _ => MAIN_THREAD,
    };
    let environment = claude_env(
        &process_env(),
        &[
            (URL_VARIABLE, &runner.link.daemon_url),
            (TOKEN_VARIABLE, &runner.link.token),
            (THREAD_VARIABLE, thread),
            // Those of an agent, when the daemon was started from its session.
            (AGENT_VARIABLE, ""),
            (SESSION_VARIABLE, ""),
        ],
    );
    let resolved = foundry_pty::resolve_command(
        command,
        environment.iter().map(|(key, value)| (key.as_str(), value.as_str())),
    );
    let tools = match &files.tools {
        // No built-in tool, and no MCP server either, those of the master included.
        None => vec!["--tools", "", "--strict-mcp-config"],
        // Built-in tools to explore the machine for context, and the search that loads the MCP tools,
        // Atlas's and the master's (the forge). No prompt can be answered in a headless run: in auto
        // mode a classifier decides instead, and turns down what the master did not ask for.
        Some(tools) => vec![
            "--mcp-config",
            &tools.mcp_config,
            "--settings",
            &tools.settings,
            "--permission-mode",
            "auto",
            "--tools",
            if tools.is_reader {
                "Read,Glob,Grep"
            } else {
                "ToolSearch,Read,Glob,Grep,Bash,WebFetch"
            },
        ]
        .into_iter()
        .chain(tools.is_reader.then_some("--strict-mcp-config"))
        .collect(),
    };
    // The prompt goes through stdin and the system prompt through a file: no free text in the
    // command line for cmd.exe to reinterpret when Windows runs `claude` through its shim.
    let mut claude = Command::new(&resolved.file);
    let mut child = in_own_group(&mut claude)
        .args(&resolved.prefix)
        // Turn by turn, which `claude -p` only accepts with --verbose: the last message alone may
        // point back to an answer written before a tool call.
        .args(["-p", "--output-format", "stream-json", "--verbose"])
        .args(["--model", &run.model])
        .args(["--system-prompt-file", &files.system_prompt, "--disable-slash-commands"])
        .args(tools)
        .args(
            run.resume_id
                .iter()
                .flat_map(|resume_id| ["--resume", resume_id.as_str()]),
        )
        .current_dir(&runner.dir)
        .env_clear()
        .envs(environment)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| {
            tr!(
                "lancement de {command} impossible : {error}",
                "{command} could not be started: {error}"
            )
        })?;
    let (pid, stdin) = (child.id(), child.stdin.take());
    let ended = child.wait_with_output();
    // A run given up (timeout, stop) ends with all it started: through a `.cmd` shim, the `node`
    // below `cmd.exe` would otherwise carry on calling the tools of Atlas. Declared after the
    // future that owns the process, so dropped first: Windows only finds the tree of a live one.
    let mut killer = TreeKiller::new(pid);
    if let Some(mut stdin) = stdin {
        // A process that exits before reading its prompt reports why in its own output.
        let _ = stdin.write_all(run.prompt.as_bytes()).await;
    }
    let output = ended.await.map_err(|error| error.to_string())?;
    killer.disarm();
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_claude_output(&stdout, output.status.success()).ok_or_else(|| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = if stderr.trim().is_empty() {
            stdout.trim()
        } else {
            stderr.trim()
        };
        let code = output
            .status
            .code()
            .map_or_else(|| tr!("inconnu", "unknown"), |code| code.to_string());
        tr!(
            "claude -p a échoué (code {code}) : {detail}",
            "claude -p failed (code {code}): {detail}"
        )
    })
}

/// Runs `claude -p` on the master's subscription, no API key. The session is a light one:
/// Atlas's own system prompt and no built-in tool but the tool search, which keeps the master's
/// MCP servers reachable (to read a ticket) without loading their schemas on every run.
pub fn create_claude_runner(
    config: &AtlasConfig,
    home: &Path,
    link: RunnerLink,
    catalogue: &LiveCatalogue,
) -> Result<ClaudeRunner> {
    let dir = home.join("orchestrator");
    std::fs::create_dir_all(&dir)?;
    let runner = Arc::new(Runner {
        command: config.claude_command.clone(),
        home: home.to_path_buf(),
        dir,
        link,
        catalogue: catalogue.clone(),
    });
    let timeout = Duration::from_secs(config.orchestrator_timeout_seconds);
    Ok(Arc::new(move |run| {
        let runner = Arc::clone(&runner);
        Box::pin(async move {
            // Giving the run up drops its process, which is killed with all it started.
            match tokio::time::timeout(timeout, run_claude(&runner, run)).await {
                Ok(result) => result,
                Err(_) => Err(tr!(
                    "claude -p n'a pas répondu en {} s (orchestratorTimeoutSeconds)",
                    "claude -p did not answer within {} s (orchestratorTimeoutSeconds)",
                    timeout.as_secs()
                )),
            }
        })
    }))
}
