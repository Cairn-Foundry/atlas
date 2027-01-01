<p>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/banner-dark.png">
    <img alt="Atlas: a factory of Claude Code agents, run by an orchestrator and steered by you" src="docs/images/banner-light.png">
  </picture>
</p>

You hand a piece of work to the orchestrator (a ticket, a merge request to review, a free task); it
assembles a workflow for the agent from a catalogue of bricks (Implementation, Review by a fresh
agent, Correction, Ship, a Plan you validate when one is worth it...) and launches it in a
dedicated worktree, on an existing branch or in the folder you name. The agent pulls its work from
a local MCP server. The orchestrator does not do the work: it assembles, follows, restarts, and
warns you when an agent needs you.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/demo-dark.webp">
  <img alt="Demo: a ticket is handed to the orchestrator, its plan approved, its code reviewed twice and its merge request delivered" src="docs/images/demo-light.webp">
</picture>

## How it works

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/story-dark.png">
  <img alt="Four steps: hand over a ticket, approve the plan, let the agents check the work, get a merge request" src="docs/images/story-light.png">
</picture>

You talk to Atlas in one main thread; each subject gets a channel of its own, where its agents work.
What a channel answers or finishes is told in the main thread too.

- **Cards** ask for your decisions: a plan, a choice, a sensitive action to confirm. What Atlas
  writes for you (code, a mail, a message) comes on a card too, with a button that copies it.
- **Tasks** hold what there is to do: what you write down, what the agents find, and, once you turn
  it on, the GitHub, GitLab and Jira issues assigned to you. A session without any tool digests their
  text first: the agents never take their orders from a ticket. Atlas sorts the tasks into one plan
  each time something changes: those it does by itself and in which order, those that wait for a fact
  it checks, those that need you. It does what you asked for, the fixes and the reports; an idea of
  its own that changes the code waits for you, and so does whatever comes from outside. You can move a
  task in the plan, and your order stands. It keeps one session free for you and stops opening merge
  requests by itself past the number you choose to review; what opens none is not limited.
- **Habits** are sentences of yours ("every morning, tell me where to start"), played when they say:
  at given hours and days, on an event, or both. For a regular check, Atlas writes and tries a small
  script that wakes it only when there is something to tell. Three of them come ready to turn on, at
  the hours and on the days you set: the **points of the day**, in the morning, in the afternoon and
  in the evening. What can wait is kept for the next one; without any, Atlas gathers it in one
  message, at most once an hour. How its own work goes does not wait: it is told in the main thread as
  it moves, one message for all of it. A point missed while the machine was off comes when it wakes.
- **Deliveries** list the merge requests of the agents by risk: read the changes, discuss them beside
  the sheet (what you want changed is handed to the channel), approve, merge one or several, of every project or of one. Your approval goes to the
  forge too; the ones Atlas gives by itself stay in Atlas. The ones assigned to you, or that wait for
  your review, are there too: Atlas reviews them as they come, and again when they change. The
  report stays in Atlas until you publish its findings on the forge, or ask for changes or comment
  with your own words; the merge request then waits for its author. It holds a card for the risk and why, one
  for each finding, the jobs of the pipeline as they run, then the changes beside the tree of their
  files, each finding under the line it is about, where the lines around a hunk open and the code can
  be coloured (Settings, General) and copied, and where a changed picture shows before and after. A
  finding is discussed in the channel of its merge request. The open threads of your colleagues show in
  the report and on the lines, where you answer, resolve or send them to the channel, one or all at
  once, with everyone who approved. Once you
  ask a colleague for a review of one of an agent, set it to wait: it comes back on top when they
  answer. Its assignees, its reviewers, its target
  branch and its labels are picked under its title and set on the forge. One of an agent that
  conflicts with its target branch says so, with a button that has Atlas resolve the conflicts. When
  the work shows on a screen, the agent hands its pictures before and after; a button opens the
  environment your pipeline deployed, or runs the project from the folder of the agent.
- **Tickets** follow the work: in progress, in review, closed once merged, on GitHub, GitLab and
  Jira. Atlas moves a ticket only to a status or a label that exists and that it recognizes without
  a doubt, never backwards; it can be turned off in the settings.
- **Quota**: Atlas stops starting work by itself past the share of your subscription you set. It asks
  Claude Code what is used every minute (`/usage`, which spends no token).

## Requirements

- Rust: `rustup` installs the version pinned in `rust-toolchain.toml`; the daemon alone builds with
  1.89 or newer
- Node 22 or newer, only to package the application: nothing runs on Node
- On Linux, the libraries the window builds against (Debian and Ubuntu names):
  `libfontconfig-dev libfreetype-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev pkg-config cmake`,
  with `jq` and `patchelf` to package, and `git` at run time
- Claude Code installed and signed in to your subscription (`claude`); no API key is used
- The MCP servers of your forges (GitLab, Jira...) configured in Claude Code: the agents use them
  to read tickets and open merge requests
- For Atlas itself to follow, review and merge the merge requests and to read and move your issues,
  either `gh` or `glab`, signed in, or an access token given in the settings (Tools). There is one
  account by host: gitlab.com and an instance of your own work side by side, Atlas picks the one of
  the remote of each project. The agents of a project get its token in their environment
- For the issues of Jira, an API token for each site, given in the settings (Tools), kept in
  `jira.json` of the folder of Atlas, readable by you only

## Getting started

```sh
git clone <repository-url> atlas && cd atlas
(cd crates && cargo build -p atlas-daemon && cargo run -p atlas-desktop)   # opens Atlas in its window
npm ci --prefix packaging && packaging/package.sh                          # builds the installable application
```

Atlas is a native desktop application, drawn with [GPUI](https://gpui.rs): there is no web version
and no web view. The client starts the daemon when none runs, waits for it to answer, then follows
it over its local API with the token it asks for. The daemon serves no page: opened in a browser,
it answers nothing useful.

The daemon is a process separate from the window: closing it does not kill the running agents.
Atlas stays in the menu bar (or the notification area), from which you can:

- bring the window back;
- quit the interface while the daemon and its agents keep working;
- stop Atlas for good, which closes the agents' sessions.

The daemon started by the client writes to `~/.atlas/daemon.log`.

On first run, Atlas creates `~/.atlas/` (or `$ATLAS_HOME`):

| File | Role |
| --- | --- |
| `config.yml` | Port, orchestrator model, allowed repositories, agent arguments, default workflow, branch names |
| `bricks/` | The catalogue: one `.yml` file per brick (instructions, model, reasoning effort, threshold, dependencies), validated by the `brick.schema.json` the daemon writes there |
| `skills/` | Skills a brick can hand its sessions (`skills: [name]`), one folder per skill holding its `SKILL.md` |
| `subagents/` | Subagents a brick can hand its sessions (`subagentTypes: [name]`), one `<name>.md` each |
| `atlas.db` | SQLite registry: agents, the workflow of each with duration and tokens per step, sessions, chat, broadcasts, projects and their notes |
| `worktrees/` | The worktrees Atlas created, removed an hour after their agent is archived unless they hold work found nowhere else |
| `agents/<id>/` | What Atlas hands to an agent's sessions: its MCP configuration, its hooks and the plugin holding its brick's skills and subagents |
| `orchestrator/` | The system prompt and the MCP configuration of the orchestrator |
| `token` | Secret shared between the daemon, the desktop application, the hooks and the agents' MCP clients |
| `jira.json` | The Jira sites connected with a token, one account by site, readable by you only |
| `forges.json` | The accounts of GitHub and GitLab connected with a token, one by host, readable by you only |
| `daemon.log` | Output of the daemon started by the client |
| `desktop.json` | Language, theme and panel width the client opens with |

The shipped catalogue holds thirteen bricks: `qualification`, `plan`, `implementation`, `tests`,
`review`, `correction`, `ship`, `review-mr` (reviewing someone else's merge request),
`review-assigned` (the same for one assigned to you, its report kept in Atlas), `tache` (free
task), `rapport` (report), `mr-watch` (run by Atlas: gathers the feedback of the merge requests) and
`address-threads` (fixes that feedback and answers each thread). `qualification` and `tests` ship
disabled: what to build is settled in the channel, and the implementation tests its own work. The
review of a work runs again until it finds nothing left to fix. An agent launched without a specific
workflow follows `defaultSteps`.

An agent is done once it shipped: it waits for no pipeline and no reviewer. Atlas goes back to the
open merge requests by itself. When one gets a failed pipeline or comments, and nobody wrote for five
minutes, its agent handles them (`mr-watch`, `address-threads`, `ship`), the same feedback never
twice. After five rounds Atlas tells you what is left instead, and "Handle the feedback", under
Deliveries, grants one more. A file hit by threads in two rounds in a row is not patched again: its
new threads are declined with a proposed follow-up ticket, or you are asked for a redesign. The
feedback of the merge requests you opened without Atlas becomes a proposed task, yours to accept.
The setting "Handle the feedback of the MRs" turns all of it off, and so does disabling `mr-watch`.

A brick added or edited in `bricks/` is taken into account without restarting Atlas, from the next
step on. If the edited catalogue is invalid, Atlas says so in the chat and keeps the previous one.
A shipped brick you have not edited follows the updates of Atlas; a brick you have edited is never
touched again.

A brick is never deleted, it is disabled: switch it off in the settings, or list its id in
`bricks/.disabled.json` (for example `["rapport"]`). It leaves the orchestrator's catalogue and no
new workflow may take it, while the agents that already have it keep it; a shipped brick stays
disabled through the updates, and `defaultSteps` goes on without it. Atlas refuses to disable a brick
that a brick in service needs (`requires`, `fixedBy`), or without which the default workflow no
longer holds.

You add a brick of your own from the settings, under Workflow: its name, when to use it, what the
agent must do and hand back. Atlas writes its file in `bricks/`, where you can take it further.

The orchestrator can change the catalogue for you: ask it to add, edit, disable or re-enable a
brick, or to install a skill or a subagent, or give it a link or a path (a repository, a folder, a
file) to install. It explores the source and proposes each item in a card of the chat that shows the
files it would write; nothing is written until you validate the card, and Atlas checks the change
again at that moment. A repository of bricks to share is laid out like `~/.atlas`: `bricks/*.yml`,
`skills/<name>/SKILL.md` with its files, `subagents/<name>.md`.

A brick may set `effort`, the reasoning effort of its sessions: `low`, `medium`, `high`, `xhigh` or
`max`. Its sessions then start with `--effort <value>`, which replaces any `--effort` of
`agentArgs`; without it, the one of `agentArgs` applies, else the default of Claude Code. Two bricks
that do not declare the same effort, or of which only one declares it, share no session.
The orchestrator can also give a single step it plans its own model and effort, which replace those
of the brick for that step: sessions are then shared according to the values of the steps.

A brick may set `cacheTtl`, how long Claude Code keeps the prompt cache its sessions write: `5m` or
`1h`; without it, `1h`. Atlas starts each step session with `CLAUDE_CODE_PROMPT_CACHE_TTL` (main
conversation) and `CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL` (subagents and other requests) set to that
value, whatever the daemon inherited, and without `FORCE_PROMPT_CACHING_5M`,
`CLAUDE_CODE_MESSAGES_PROMPT_CACHE_TTL` or `ENABLE_PROMPT_CACHING_1H`. A 5 minute write costs less
than a one hour one, but a pause of more than 5 minutes loses it. Two steps whose sessions do not
run with the same TTL never share a live process: a later step of the same session group still
resumes the conversation, in a new process with its own TTL. The orchestrator is not concerned.
The user can pick the TTL of any brick that opens sessions in the settings, under the bricks: the
choice is kept in `~/.atlas/bricks/.cache-ttl.json`, goes over the brick's file, which is not
rewritten and so keeps following the updates, and counts from the next session of the brick.

A brick names the skills and subagents its sessions need in `skills` and `subagentTypes`; they
are read from `skills/` and `subagents/` and handed to that session only, as a plugin, on top of
what Claude Code already loads from `~/.claude`. In the session, a subagent is called
`atlas:<name>`, and a skill or subagent reaches the skill's own files through
`${CLAUDE_PLUGIN_ROOT}/skills/<skill>/`. Atlas ships the `deep-review` skill and the `minos`
subagent the review bricks use; like a brick, a shipped file follows the updates until you edit it.

Declare your repositories in `config.yml` so the orchestrator can launch agents in them:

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

The orchestrator can also add a repository at your request, from the chat. Each project has its
memory: notes (the host of an API, an install command, an access) every agent of the project reads
at the start of its session. An agent that learns such a thing offers you to keep it.

The other settings of `config.yml`:

| Key | Default | Role |
| --- | --- | --- |
| `port` | `4317` | Port of the daemon, on `127.0.0.1` |
| `orchestratorModel` | `sonnet` | Model of the orchestrator (`claude -p`) |
| `claudeCommand` | `claude` | Command that starts Claude Code |
| `agentArgs` | `[]` | Arguments added to every agent session; the `effort` of a brick replaces their `--effort` |
| `defaultSteps` | `implementation`, `review`, `correction`, `ship` | Workflow of an agent launched without a specific one |
| `branchPattern` | `{type}/{ticket}/{name}` | Name of a new branch |
| `supervisorIntervalSeconds` | `30` | Delay between two supervisor passes |
| `approvalTimeoutSeconds` | `180` | Wait for a validation by the orchestrator before the step is approved as it stands |
| `orchestratorTimeoutSeconds` | `600` | Time after which a run of the orchestrator is given up |
| `orchestratorMaxContextTokens` | `60000` | Context size past which the chat moves to a fresh session |

The agents run with `--permission-mode bypassPermissions`, each in its own worktree; those whose
work comes from an issue run in `auto` instead. When the first
agent is launched in a repository, Atlas marks that repository as trusted in `~/.claude.json` (or
`$CLAUDE_CONFIG_DIR/.claude.json`): Claude Code files the trust of worktrees under their main
repository, so no agent stops on the trust question. The settings Atlas hands each session also
skip the warning of bypassPermissions, which would otherwise stop it before it starts.

The orchestrator runs `claude -p` in `--permission-mode auto`, with `Read`, `Glob`, `Grep`, `Bash`
and `WebFetch` to explore the machine for context: Claude Code's classifier turns down what the
user did not ask for, and its prompt tells it to change nothing unless he asks.

The review starts each pass with `/deep-review`: that skill can only be triggered as a command, not
by the model. It ships with Atlas in `~/.atlas/skills/deep-review`, with the `minos` subagent it
launches.

## Systems

| OS | Specifics |
| --- | --- |
| macOS | Native notifications through `osascript`: macOS attributes them to Script Editor, which may have to be allowed in the notification settings. `caffeinate` keeps the Mac from sleeping on idle, if you choose it in the welcome or the settings: never (the default), by hand with the cup of coffee of the left bar, or on its own as long as something runs |
| Linux | Packaged as `.deb` and AppImage, for glibc 2.35 or newer (Ubuntu 22.04, Debian 12). The window is drawn through Vulkan, or OpenGL without it, on X11 or XWayland. Without a graphics card, the software Vulkan of an old Mesa (23.2, the one of Ubuntu 22.04) leaves it black: start Atlas with `VK_DRIVER_FILES=/nonexistent VK_ICD_FILENAMES=/nonexistent` to draw through OpenGL. Notifications through `notify-send` (package `libnotify-bin`). The machine is kept awake with the same choice as on macOS, by the first of `systemd-inhibit`, `elogind-inhibit`, `gnome-session-inhibit`, `kde-inhibit` and `caffeinate` found on the `PATH`. Closing the window quits the interface, the daemon and its agents carry on: a desktop without a tray (stock GNOME) would have no way to bring a hidden window back. A `setup` command runs under `sh`, which is `dash` on Debian and Ubuntu: no `source`, no `[[ ]]`. Started from the desktop menu, Atlas may not see the `PATH` of your terminal: give `claudeCommand` an absolute path if `claude` is not found |
| Windows | Terminal through ConPTY; `claude.exe` (native installer) is started directly, a `claude.cmd` (npm) goes through `cmd.exe` |

## Layout

| Folder | Content |
| --- | --- |
| `crates/atlas-daemon` | The daemon: HTTP and WebSocket API, SQLite registry, PTY sessions, supervisor, orchestrator, MCP servers, Claude Code `hook` command |
| `crates/atlas-link` | How a local program finds and reaches the daemon: folder, port, token, local HTTP requests |
| `crates/foundry-git` | Git working folders (worktrees), a crate shared by the Cairn Foundry suite |
| `crates/foundry-pty` | Processes on a pseudo-terminal and screen mirror, a crate shared by the Cairn Foundry suite |
| `crates/atlas-desktop` | The client, drawn with GPUI: the factory, the orchestrator's chat, the agents' terminal, the menu bar icon, the updates and the start of the daemon |
| `packaging` | The scripts that make the installable packages; the Tauri bundler makes those of macOS and Windows |

All the Rust lives in `crates/` (a single Cargo workspace). What the daemon sends is described by
its `contract.rs` only: its tests write `crates/atlas-daemon/contract-sample.json`, a sample with
every field and every name, and those of the client check that it reads all of it. The daemon
derives `brick.schema.json` from its `Brick` type. After a contract change:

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

To run Atlas without touching your real factory, point `ATLAS_HOME` at a throwaway folder whose
`config.yml` sets another `port`.

The rules to follow when contributing, as a human or as an agent, are in [AGENTS.md](AGENTS.md);
the sign-off and the license of a contribution are in [CONTRIBUTING.md](CONTRIBUTING.md).

## Security

The daemon only listens on `127.0.0.1`. It refuses requests whose host is not local (DNS
rebinding) and all those, HTTP as well as WebSocket, sent by a web page it does not know.
Every route but the health check `/api/health` asks for the token of `~/.atlas/token`, readable by
its owner only like the files that copy it: a browser or another local program that does not hold
it gets nothing.

## License

Atlas is distributed under the [GNU Affero General Public License v3.0](LICENSE), or any later
version (`AGPL-3.0-or-later`).

## Trademark

Cairn Foundry(TM) is a trademark of Benjamin Bonneton. The license covers the source code, not the
name or the logo. See [TRADEMARK.md](TRADEMARK.md).

## Copyright

Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors. See [AUTHORS](AUTHORS).
