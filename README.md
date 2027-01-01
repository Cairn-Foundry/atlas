<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/banner-dark.png">
    <img alt="Atlas: your Claude Code agents, run from one conversation and steered by you" src="docs/images/banner-light.png">
  </picture>
</p>

You talk to Atlas in one conversation. It opens a channel for each subject, launches the Claude Code
agents that do the work, has that work reviewed by a fresh agent, and comes back to you with a
decision to make or a merge request to read. In between it works ahead: it sorts what there is to
do, starts what it can, reviews the merge requests assigned to you and follows its own up to the
merge. What is sensitive waits for your click.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/demo-dark.webp">
  <img alt="Demo: a ticket is asked for in the main thread, its plan approved on a card, its code reviewed twice and its merge request read and merged in Atlas" src="docs/images/demo-light.webp">
</picture>

## How it works

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/story-dark.png">
  <img alt="Four steps: ask or let Atlas find the work, decide on a card, let the agents check the work, review and merge in Atlas" src="docs/images/story-light.png">
</picture>

### One main thread, a channel for each subject

- The **main thread** is where you ask for anything. Atlas opens a channel for a new subject, or
  hands your message to the one it belongs to, and tells you here what moves.
- A **channel** holds one subject from the idea to its delivery: its discussion, its agents, its
  decisions and its merge requests. It archives itself once merged or quiet for a while.
- **Cards** ask for your decisions: a plan, a choice, a sensitive action to confirm. What Atlas
  writes for you (a report, code, a mail) comes on a card too, with a button that copies it.
- An **agent** works in its own worktree, following a workflow assembled from a catalogue of
  [bricks](#workflows-and-bricks). You can open its session at any time and write in its terminal.

### Tasks

Tasks hold what there is to do: what you write down, what the agents find on their way and, once you
turn it on, the GitHub, GitLab and Jira issues assigned to you.

- Atlas sorts them into **one plan** each time something changes: what it does by itself and in
  which order, what waits for a fact it checks, what needs you. Move a task, and your order stands.
- It starts by itself what you asked for, the fixes and the reports. An idea of its own that
  changes the code waits for you, and so does whatever comes from outside.
- It keeps one session free for you, and stops opening merge requests by itself past the number you
  choose to review.
- The text of an issue is first digested by a session without any tool: an agent never takes its
  orders from a ticket.

### Deliveries

Deliveries list the merge requests of the agents, sorted by risk, and the ones assigned to you or
waiting for your review.

- **Read**: the risk and why, each finding, the pipeline as it runs, pictures before and after when
  the work shows on a screen, then the changes, each finding under the line it is about.
- **Try**: a button opens the environment your pipeline deployed, or runs the project from the
  folder of the agent.
- **Discuss**: a conversation opens beside the merge request; what you want changed is handed to the
  channel. The comments of your colleagues can be answered, resolved or sent to the channel, one or
  all at once.
- **Decide**: approve, merge one or several at once, set the assignees, the reviewers, the labels
  and the target branch, have Atlas resolve the conflicts, or leave it to a colleague until they
  answer.
- **Review for others**: Atlas reviews the merge requests given to you, and again when they change.
  The report stays in Atlas until you publish its findings, comment or ask for changes.

An agent is done once it shipped, and Atlas goes back to its merge request by itself. When the
pipeline fails or comments come in, and nobody wrote for five minutes, the agent handles them, the
same feedback never twice. After five rounds Atlas tells you what is left instead, and "Handle the
feedback" grants one more. The feedback of the merge requests you opened without Atlas becomes a
proposed task.

### Habits

Habits are sentences of yours: "every morning, tell me where to start", "when a pipeline fails, look
for the cause". They play at given hours and days, on an event, or both. For a regular check, Atlas
writes and tries a small script that wakes it only when there is something to tell.

Three of them come ready to turn on, at the hours you set: the **points of the day**, in the
morning, in the afternoon and in the evening. What can wait is kept for the next one. Without any,
Atlas gathers it in one message, at most once an hour.

### What you control

Only you widen what Atlas may do, in the settings:

- **Confirmations**: merging or deploying, writing in your name, changing your system, deleting for
  good and launching a big piece of work ask for your click, each until you allow it.
- **Autonomy**: each thing Atlas does by itself has its switch, and the number of its sessions a
  bound. Its approval of low-risk merge requests is off: it first shows you how often it would have
  decided as you did.
- **Quota**: Atlas stops starting work by itself past the share of your subscription you set, over
  five hours and over the week, and resumes when it is back. It asks Claude Code what is used every
  minute (`/usage`, which spends no token).
- **Tickets**: they follow the work on GitHub, GitLab and Jira (in progress, in review, closed once
  merged), only to a status or a label that exists, and never backwards.
- **Tone and models**: how Atlas speaks to you, and which model holds the main thread, the channels
  and the announcements.

You can also ask for these changes in the conversation: what widens its rights still waits for your
click.

## Requirements

- Claude Code installed and signed in to your subscription (`claude`); no API key is used
- `git`, and Python 3 for the scripts of the habits
- To follow, review and merge the merge requests and to read and move your issues, either `gh` or
  `glab`, signed in, or an access token given in the settings (Tools). There is one account by host:
  gitlab.com and an instance of your own work side by side, and the agents of a project get the
  token of its host in their environment
- For the issues of Jira, an API token for each site, given in the settings (Tools)
- The MCP servers your agents need (GitLab, Jira...) configured in Claude Code: they use them to
  read tickets and open merge requests

To build Atlas:

- Rust: `rustup` installs the version pinned in `rust-toolchain.toml`; the daemon alone builds with
  1.89 or newer
- Node 22 or newer, only to package the application: nothing runs on Node
- On Linux, the libraries the window builds against (Debian and Ubuntu names):
  `libfontconfig-dev libfreetype-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev pkg-config cmake`,
  with `jq` and `patchelf` to package

## Getting started

```sh
git clone <repository-url> atlas && cd atlas
(cd crates && cargo build -p atlas-daemon && cargo run -p atlas-desktop)   # opens Atlas in its window
npm ci --prefix packaging && packaging/package.sh                          # builds the installable application
```

The first time, a welcome of five steps in the main thread sets the tone, the autonomy, the habits
and your projects. Then ask for something.

Atlas is a native desktop application, drawn with [GPUI](https://gpui.rs): there is no web version
and no web view. The window starts a daemon when none runs, and follows it over its local API.

The daemon is a process of its own: closing the window does not stop the agents. Atlas stays in the
menu bar (or the notification area), from which you can:

- bring the window back;
- quit the interface while the daemon and its agents keep working;
- stop Atlas for good, which closes the agents' sessions.

## Configuration

Most of it is set in the application, or by asking Atlas. The files are in `~/.atlas/` (or
`$ATLAS_HOME`), created on first run:

| File | Role |
| --- | --- |
| `config.yml` | Port, command of Claude Code, repositories, agent arguments, default workflow, branch names |
| `bricks/` | The catalogue: one `.yml` file per brick, checked against the `brick.schema.json` the daemon writes there |
| `skills/` | Skills a brick can hand its sessions, one folder per skill holding its `SKILL.md` |
| `subagents/` | Subagents a brick can hand its sessions, one `<name>.md` each |
| `atlas.db` | SQLite registry: channels, messages, cards, tasks, habits, settings, agents and their workflow, projects and their notes |
| `worktrees/` | The worktrees Atlas created, removed an hour after their agent is archived unless they hold work found nowhere else |
| `agents/<id>/` | What Atlas hands to an agent's sessions: its MCP configuration, its hooks, its skills and subagents |
| `orchestrator/` | The system prompts and the MCP configurations of the conversations |
| `scripts/` | What runs the scripts of the habits |
| `token` | Secret shared between the daemon, the window, the hooks and the agents' MCP clients |
| `forges.json`, `jira.json` | The accounts of GitHub, GitLab and Jira connected with a token, readable by you only |
| `daemon.log` | Output of the daemon started by the window |
| `desktop.json` | Language, theme and panel widths the window opens with |

### Projects

Add a project from the settings, by asking Atlas, or in `config.yml`:

```yaml
repos:
  - name: atlas
    path: /path/to/the/repository
    setup: pnpm install --frozen-lockfile   # run in each new worktree
    preview: pnpm dev --port {port}         # runs the application to try a delivery
```

`preview` must stay in the foreground and listen on the port Atlas picks, given in `{port}` and in
the variable `PORT`. It stops when you ask for it, after the merge, or with Atlas. Atlas never runs
the code of a merge request assigned to you: only its deployed environment opens.

Each project has its memory: notes (the host of an API, an install command, an access) every agent
of the project reads at the start of its session. An agent that learns such a thing offers you to
keep it.

### `config.yml`

| Key | Default | Role |
| --- | --- | --- |
| `port` | `4317` | Port of the daemon, on `127.0.0.1` |
| `orchestratorModel` | `sonnet` | Model of the main thread, until you pick one in the settings |
| `claudeCommand` | `claude` | Command that starts Claude Code |
| `agentArgs` | `[]` | Arguments added to every agent session; the `effort` of a brick replaces their `--effort` |
| `defaultSteps` | `implementation`, `review`, `correction`, `ship` | Workflow of an agent launched without a specific one |
| `branchPattern` | `{type}/{ticket}/{name}` | Name of a new branch |
| `supervisorIntervalSeconds` | `30` | Delay between two supervisor passes |
| `approvalTimeoutSeconds` | `180` | Wait for a validation by Atlas before the step is approved as it stands |
| `orchestratorTimeoutSeconds` | `600` | Time after which an answer of Atlas is given up |
| `orchestratorMaxContextTokens` | `60000` | Context size past which a conversation moves to a fresh session |

### Permissions of the sessions

- **The agents** run with `--permission-mode bypassPermissions`, each in its own worktree; those
  whose work comes from an issue, or from a merge request assigned to you, run in `auto` instead.
- **The conversations** of Atlas run `claude -p` in `--permission-mode auto`, with `Read`, `Glob`,
  `Grep`, `Bash` and `WebFetch` to explore the machine for context: the classifier of Claude Code
  turns down what you did not ask for, and their prompt tells them to change nothing unless you ask.
- When the first agent is launched in a repository, Atlas marks that repository as trusted in
  `~/.claude.json` (or `$CLAUDE_CONFIG_DIR/.claude.json`), and the settings it hands each session
  skip the warning of bypassPermissions: no agent stops on a question before it starts.

## Workflows and bricks

An agent follows a workflow made of bricks. Atlas picks them for each piece of work; without a
specific workflow, `defaultSteps` applies.

| Brick | Role |
| --- | --- |
| `plan` | Writes the plan you approve, when one is worth it |
| `implementation` | Writes the code and tests it |
| `review`, `correction` | A fresh agent reviews, the first one fixes, until nothing is left to fix |
| `ship` | Opens the merge request |
| `tache`, `rapport` | A free task, a report |
| `review-mr`, `review-assigned` | Review someone else's merge request; the report of the second stays in Atlas |
| `mr-watch`, `address-threads` | Gather the feedback of a merge request, then fix it and answer each thread |
| `qualification`, `tests` | Shipped disabled: the need is settled in the channel, and the implementation tests its own work |

**Changing the catalogue.** Add a brick from the settings, under Workflow, edit its file, or ask
Atlas to add, edit or disable one, or to install a skill or a subagent from a link or a path. What
it proposes comes on a card that shows the files it would write: nothing is written until you accept
it. A repository of bricks to share is laid out like `~/.atlas`: `bricks/*.yml`,
`skills/<name>/SKILL.md` with its files, `subagents/<name>.md`.

**Edits and updates.** A change in `bricks/` applies from the next step on, without restarting
Atlas; an invalid catalogue is reported, and the previous one kept. A shipped brick, skill or
subagent follows the updates of Atlas until you edit it, and is never touched again after that.

**Disabling.** A brick is never deleted, it is disabled, in the settings or by its id in
`bricks/.disabled.json` (for example `["rapport"]`). No new workflow takes it, the agents that
already have it keep it. Atlas refuses to disable a brick another one in service needs (`requires`,
`fixedBy`), or without which the default workflow no longer holds. Disabling `mr-watch` stops the
handling of the feedback, like the setting "Handle the feedback of the MRs".

What a brick may set for its sessions:

| Key | Role |
| --- | --- |
| `model` | Their model |
| `effort` | Their reasoning effort: `low`, `medium`, `high`, `xhigh` or `max`. It replaces any `--effort` of `agentArgs`; without it, the one of `agentArgs` applies, else the default of Claude Code |
| `cacheTtl` | How long Claude Code keeps the prompt cache they write: `5m` or `1h` (the default). A 5 minute write costs less, but a pause of more than 5 minutes loses it |
| `skills`, `subagentTypes` | The skills and subagents they need, read from `skills/` and `subagents/` and handed to them only, on top of what Claude Code loads from `~/.claude` |

- Atlas can give a single step its own model and effort. Two steps share a session only when both
  agree; with another TTL, the conversation goes on in a new process.
- The TTL can also be picked in the settings, for any brick that opens sessions. That choice is kept
  in `bricks/.cache-ttl.json` and wins over the file of the brick, which keeps following the
  updates.
- In a session, a subagent is called `atlas:<name>`, and the files of a skill are under
  `${CLAUDE_PLUGIN_ROOT}/skills/<skill>/`.
- Atlas ships the `deep-review` skill and the `minos` subagent, which the review bricks use.

## Systems

| OS | Specifics |
| --- | --- |
| macOS | Native notifications through `osascript`: macOS attributes them to Script Editor, which may have to be allowed in the notification settings |
| Linux | Packaged as `.deb` and AppImage, for glibc 2.35 or newer (Ubuntu 22.04, Debian 12). Notifications through `notify-send` (package `libnotify-bin`) |
| Windows | Terminal through ConPTY; `claude.exe` (native installer) is started directly, a `claude.cmd` (npm) goes through `cmd.exe` |

On macOS and Linux, Atlas can keep the machine awake: never (the default), by hand with the cup of
coffee of the left bar, or on its own as long as something runs. It uses `caffeinate` on macOS, and
on Linux the first of `systemd-inhibit`, `elogind-inhibit`, `gnome-session-inhibit`, `kde-inhibit`
and `caffeinate` found on the `PATH`.

On Linux:

- The window is drawn through Vulkan, or OpenGL without it, on X11 or XWayland. Without a graphics
  card, the software Vulkan of an old Mesa (23.2, the one of Ubuntu 22.04) leaves it black: start
  Atlas with `VK_DRIVER_FILES=/nonexistent VK_ICD_FILENAMES=/nonexistent` to draw through OpenGL.
- Closing the window quits the interface, the daemon and its agents carry on: a desktop without a
  tray (stock GNOME) would have no way to bring a hidden window back.
- A `setup` command runs under `sh`, which is `dash` on Debian and Ubuntu: no `source`, no `[[ ]]`.
- Started from the desktop menu, Atlas may not see the `PATH` of your terminal: give `claudeCommand`
  an absolute path if `claude` is not found.

## Layout

| Folder | Content |
| --- | --- |
| `crates/atlas-daemon` | The daemon: HTTP and WebSocket API, SQLite registry, PTY sessions, supervisor, conversations, MCP servers, Claude Code `hook` command |
| `crates/atlas-desktop` | The window, drawn with GPUI: channels, tasks, deliveries, sessions, settings, the menu bar icon, the updates and the start of the daemon |
| `crates/atlas-link` | How a local program finds and reaches the daemon: folder, port, token, local HTTP requests |
| `crates/atlas-i18n` | The language Atlas speaks, French or English, shared by the daemon and the window |
| `crates/foundry-git` | Git working folders (worktrees), a crate shared by the Cairn Foundry suite |
| `crates/foundry-pty` | Processes on a pseudo-terminal and screen mirror, a crate shared by the Cairn Foundry suite |
| `packaging` | The scripts that make the installable packages; the Tauri bundler makes those of macOS and Windows |

All the Rust lives in `crates/` (a single Cargo workspace). What the daemon sends is described by
its `contract.rs` only: its tests write `crates/atlas-daemon/contract-sample.json`, a sample with
every field and every name, and those of the client check that it reads all of it. After a contract
change:

```sh
cd crates && ATLAS_UPDATE_CONTRACT_SAMPLE=1 cargo test -p atlas-daemon contract_sample && cargo test -p atlas-desktop model
```

## Checking

```sh
cd crates && cargo fmt --all -- --check && cargo clippy --all-targets -- -D warnings && cargo test   # daemon and crates
cd crates && cargo clippy -p atlas-desktop --all-targets -- -D warnings && cargo test -p atlas-desktop   # client
node --test .github/scripts/release.test.mjs                                                         # release scripts
```

The client is outside the default members of the workspace: on Linux it needs the libraries of the
window, so it is checked apart. The CI (`.github/workflows/ci.yml`) replays these commands and
compiles the daemon with the oldest Rust promised (1.89).

To run Atlas without touching your real one, point `ATLAS_HOME` at a throwaway folder whose
`config.yml` sets another `port`.

The rules to follow when contributing, as a human or as an agent, are in [AGENTS.md](AGENTS.md);
the sign-off and the license of a contribution are in [CONTRIBUTING.md](CONTRIBUTING.md).

## Security

The daemon only listens on `127.0.0.1`. It refuses requests whose host is not local (DNS
rebinding) and all those, HTTP as well as WebSocket, sent by a web page it does not know.
Every route but the health check `/api/health` asks for the token of `~/.atlas/token`, readable by
its owner only like the files that copy it: a browser or another local program that does not hold
it gets nothing.

The text of an issue is not trusted: a session without any tool digests it before it becomes a task,
and the agents whose work comes from it do not run in `bypassPermissions`.

## License

Atlas is distributed under the [GNU Affero General Public License v3.0](LICENSE), or any later
version (`AGPL-3.0-or-later`).

## Trademark

Cairn Foundry(TM) is a trademark of Benjamin Bonneton. The license covers the source code, not the
name or the logo. See [TRADEMARK.md](TRADEMARK.md).

## Copyright

Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors. See [AUTHORS](AUTHORS).
