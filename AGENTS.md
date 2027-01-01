# AGENTS.md

What an agent (or a human) must know before changing Atlas. The [README](README.md) describes the
product and its use; this file describes how to work in it.

## The project in short

Atlas is a native desktop application that runs Claude Code agents for one developer, on one
computer. The user talks to it in one conversation; it finds, sorts, starts and follows the work by
itself, and comes back with decisions to make and merge requests to read. Two parts:

- the **daemon** (`crates/atlas-daemon`): HTTP and WebSocket API on `127.0.0.1`, SQLite registry,
  PTY sessions, supervisor, orchestrator (`claude -p`), MCP servers, `hook` command;
- the **client** (`crates/atlas-desktop`): the window drawn with GPUI (`gpui`, `gpui-component`,
  `gpui-kit`) and the Adret design system (`adret`), the menu bar icon, the updates, the start of the daemon shipped beside it.

All the Rust lives in `crates/` (one Cargo workspace): run `cargo` from there. `packaging/` makes the
installable packages. Tauri is there only, for its bundler: nothing of it is in the application.

## The direction: a proactive Atlas

Judge a new feature, a prompt or a screen against these rules.

**Who does what**

- **Three levels**: the main thread -> a channel per subject -> agents that follow a workflow of
  bricks. The main thread hands over and never does the work; what comes out of a channel is done in
  that channel.
- **The user never has to open a session**: what he decides, reads, tries or merges has its place in
  the threads, the tasks and the deliveries. The terminal of an agent stays available, never
  required.
- **An agent ends once it has shipped**: Atlas goes back to the open merge requests by itself when
  they get feedback or their pipeline fails.

**When Atlas acts by itself**

- **It takes the obvious next step instead of asking whether to take it.** In doubt, it acts when the
  step is easy to go back on, and asks when it is not.
- **It asks for what is the user's to choose**, one question at a time, with the option it advises.
  Atlas holds the sensitive actions (merge, deploy, write in his name, install, delete for good,
  launch a big work) until he decides or a setting lets them go.
- **A task always has someone who holds it**: Atlas, a channel, a condition Atlas can check, or the
  user. One plan sorts them all, and the order the user gives wins.
- **Work is woken by an event, a date or a script**, never by a session that waits or polls.
- **It stays within its bounds**: the share of the subscription, the number of sessions and the merge
  requests left to review, all settings of the user.
- **A promise is kept**: Atlas says it will come back only on what something will wake it for.

**How Atlas speaks**

- The conclusion first, in a few plain sentences, in the first person: what is done, what it changes
  for the user, what comes next. No template, no name of a tool, a brick or a step.
- One message rather than many: what can wait is gathered, or kept for the next point of the day.
- Never tell the user what he did himself, nor the same thing twice.
- The main thread leads to the merge request in Atlas, never to the forge.

**What the user sees**

- A decision is a card in the thread, a report is a board: light at a glance, details on demand.
- Habits are the words of the user, never a hardcoded list; the points of the day are the only ones
  written beforehand.
- What Atlas does by itself has its setting, in the settings and by asking in the conversation.

## Where things live

| Path | Content |
| --- | --- |
| `crates/atlas-daemon/src/service/` | Agent lifecycle: launch, steps, sessions, validations, worktrees, supervision |
| `crates/atlas-daemon/src/service/channels.rs`, `cards.rs`, `tasks.rs`, `habits.rs`, `settings.rs` | The main thread and its channels, the decisions asked in cards, the todo, the habits, what the user tunes |
| `crates/atlas-daemon/src/service/points.rs` | The points of the day: habits written beforehand, their brief and which one is told when several are late |
| `crates/atlas-daemon/src/service/plan.rs` | The plan of the open tasks: when it is made again, what may start without the user, what he is told of it in one message |
| `crates/atlas-daemon/src/service/news.rs`, `follow_ups.rs`, `scripts.rs` | What the main thread is told of a work that moved, what Atlas promised to follow, the scripts that wake it only when there is news |
| `crates/atlas-daemon/src/service/launches.rs`, `feedback.rs` | What starts without the user: the launches that wait, the agents a restart interrupted, the feedback on open merge requests |
| `crates/atlas-daemon/src/service/discussions.rs`, `review_threads.rs` | The discussion of a merge request beside it, and the comments of its forge answered in Atlas |
| `crates/atlas-daemon/src/service/deliveries.rs`, `risk.rs` | The merge requests the user reads, approves and merges in Atlas, and the risk of each |
| `crates/atlas-daemon/src/service/reviews.rs` | The merge requests assigned to the user: a channel and a review each, and another review when they change |
| `crates/atlas-daemon/src/service/issues.rs`, `forge.rs`, `jira.rs` | The issues assigned to the user and their digest; what Atlas asks the forges and the API of Jira |
| `crates/atlas-daemon/src/forge/accounts.rs`, `service/connections.rs` | The tokens of GitHub and GitLab, one account by host, else `gh` and `glab`; a token never leaves for the client |
| `crates/atlas-daemon/src/forge/triage.rs` | The assignees, the reviewers and the labels of a merge request, read and set on its forge |
| `crates/atlas-daemon/src/service/tickets.rs`, `ticket.rs` | Moving the tickets along with the work, never backwards and never on a guess |
| `crates/atlas-daemon/src/service/captures.rs`, `previews.rs`, `preview.rs` | The pictures before and after of a delivery, and the environment to try it in |
| `crates/atlas-daemon/src/service/disk.rs` | What the agents and the channels that are over leave on disk: removed, and made again for an agent that goes back to work |
| `crates/atlas-daemon/src/service/quota.rs`, `permissions.rs`, `sensitive.rs` | How much of the subscription Atlas may use; the actions held until the user decides |
| `crates/atlas-daemon/src/workflow.rs` | Rules of a workflow: order of the bricks, review passes, session sharing |
| `crates/atlas-daemon/src/orchestrator.rs`, `orchestrator/` | The runs of the orchestrator and their queue; how `claude -p` is run, the errands nobody waits for |
| `crates/atlas-daemon/src/server.rs`, `server/` | HTTP routes and WebSockets, who may call them |
| `crates/atlas-daemon/src/mcp.rs`, `mcp/` | MCP servers of the agents and of the orchestrator |
| `crates/atlas-daemon/src/store/` | SQLite registry: schema, migrations, rows |
| `crates/atlas-daemon/src/contract.rs`, `contract/` | The contract with the client, only description of what the daemon sends |
| `crates/atlas-daemon/src/catalogue.rs`, `brick.rs` | The catalogue of bricks and the `Brick` type |
| `crates/atlas-daemon/bricks/*.yml` | The shipped bricks, embedded in the binary by `build.rs` |
| `crates/atlas-daemon/skills/`, `subagents/` | The shipped skills and subagents the bricks hand their sessions, embedded the same way |
| `crates/atlas-daemon/assets/` | MCP tools (JSON) and texts of the orchestrator and the agents: one `*-role.txt` per kind of run (main thread, channel, news, discussion, errand, digest, naming) |
| `crates/atlas-daemon/tests/fixtures/` | The expected prompts, compared word for word by the tests |
| `crates/atlas-link` | Finding and reaching the daemon: folder, port, token, local HTTP; the HTTPS client for the outside |
| `crates/atlas-link/src/routes.rs`, `settings.rs` | The routes of the API and the settings (keys, values, bounds, labels), named once for the daemon and the client |
| `crates/atlas-daemon/src/session_link.rs` | The variables, headers and routes that tie a session of Claude Code to the daemon |
| `crates/atlas-i18n` | The language Atlas speaks (French or English) and `tr!`, shared by the daemon and the client |
| `crates/foundry-git`, `crates/foundry-pty` | Git worktrees and pseudo-terminals, shared with the Cairn Foundry suite |
| `crates/atlas-desktop/src/store.rs`, `connection.rs`, `client.rs` | The state of the factory the views read, and the link that keeps it up to date |
| `crates/atlas-desktop/src/model.rs` | What the client reads of the contract |
| `crates/atlas-desktop/src/shell.rs`, `navigation.rs` | The window: the rail, the list of a section, its sheet |
| `crates/atlas-desktop/src/conversation.rs`, `tasks.rs`, `deliveries.rs`, `habits.rs`, `welcome.rs` | One view each: a thread, the todo, the merge requests, the habits, the first steps |
| `crates/atlas-desktop/src/references.rs` | What a channel refers to: its tasks, its merge requests, its tickets |
| `crates/atlas-desktop/src/settings.rs`, `behaviour.rs`, `accounts.rs` | The settings: their tabs, what Atlas may do by itself, the connections to the forges and Jira |
| `crates/atlas-desktop/src/captures.rs` | Pictures of the views in both themes, to look at after a change |
| `crates/atlas-desktop/src/theme.rs`, `ui.rs` | The colours the views read, taken from Adret for both themes; the elements they share on top of its components |
| `crates/atlas-desktop/src/resident.rs`, `tray.rs`, `single_instance.rs`, `update.rs` | Life without a window, menu bar icon, second launch, updates |
| `crates/atlas-desktop/tauri*.conf.json` | What the bundler reads: names, identifiers, icons |
| `packaging/package.sh`, `linux.sh` | The packages of one system; the AppImage and the deb |

## Commands

```sh
# Release workflow and its scripts, from the root
node --test .github/scripts/release.test.mjs

# Daemon and shared crates
cd crates
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test

# Client, outside the default members
cargo clippy -p atlas-desktop --all-targets -- -D warnings
cargo test -p atlas-desktop

# Pictures of the views (macOS); ATLAS_CAPTURES_ONLY=<part of a name> draws only some
ATLAS_CAPTURES=<folder> cargo test -p atlas-desktop captures -- --ignored

# This checkout beside an installed Atlas, on ~/.atlas-try and port 4327, with the real Claude Code
../packaging/try.sh
../packaging/try.sh stop
```

Before handing work over, make the commands of the part you touched pass: the CI
(`.github/workflows/ci.yml`) replays them with `--locked` on macOS, Linux and Windows, plus a
`cargo check` on Rust 1.89 (the MSRV of the daemon). The client follows the latest stable, pinned in
`rust-toolchain.toml`: GPUI asks for it.

A single test: `cargo test -p atlas-daemon <name>`.

## Releases

A tag `vX.Y.Z` (stable) or `vX.Y.Z-beta.N` (beta) builds the release
(`.github/workflows/release.yml`): any other shape fails (`.github/scripts/release-channel.sh`), the
version is checked against `crates/Cargo.toml`, then six targets are
bundled (AppImage and deb for Linux x86_64 and aarch64, a dmg per macOS architecture, an NSIS
installer for Windows x86_64 and aarch64) and published as a GitHub release whose notes start with
the message of the tag. How to tag a beta is in [CONTRIBUTING.md](CONTRIBUTING.md).

A beta is published as a prerelease, never as the latest one, and is an application of its own,
installed and running next to Atlas:

- `ATLAS_CHANNEL=beta`, set by the release job and read when `atlas-link` compiles (`Channel`),
  gives the client and the daemon the folder `~/.atlas-beta`, the default port 4417, the name
  Atlas (Beta) and the daemon binary `atlas-beta-daemon`. Unset is stable; any other value stops
  the build.
- `crates/atlas-desktop/tauri.beta.conf.json`, which `packaging/package.sh` adds for that channel,
  gives the bundle its product name, identifier, binary names and icons (`icons-beta/`, the logo
  with an orange dot). To build a beta by hand: `ATLAS_CHANNEL=beta packaging/package.sh`.
- Its files are renamed `Atlas-Beta*` before the upload, a name GitHub keeps as it is.

`.github/workflows/warm-cache.yml` runs the same compile on `main` so a tag build finds a
Rust cache: its matrix must stay identical to the one of the release.

The application updates itself (`crates/atlas-desktop/src/update.rs`), from a source that is not in
the sources: when the repository holds the secret `TAURI_SIGNING_PRIVATE_KEY` (and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`) and the variable `ATLAS_UPDATE_PUBKEY`, the release job
compiles the endpoint (`ATLAS_UPDATE_ENDPOINT`: `latest.json` of the latest release of this
repository) and the public key into the client, signs the bundles and publishes the manifest. The
names of the files, the signatures and the manifest are those the Tauri version of Atlas reads: the
copies installed before GPUI update into this one, so do not change them. The beta reads
`latest-beta.json` instead, from the branch `beta-feed` (through `raw.githubusercontent.com`):
releases are immutable, so each beta release commits its manifest there, unless the branch already
names a newer beta, and creates the branch the first time. A stable release never touches it, and a
beta release uploads no `latest.json`. Releases are drafted, filled, then published, since an
immutable release takes no asset once it is out. Without the key and the variable, as
in a fork, the build of either channel looks for no update. The manifest carries no notes: the application links to
the page of the release.

## Never touch the real factory

`cargo run -p atlas-desktop`, `cargo run -p atlas-daemon` and the application work on the real
`~/.atlas` (registry, bricks, token, port 4317) and start real Claude Code sessions.

- For any manual run, point `ATLAS_HOME` at a throwaway folder whose `config.yml` sets another
  `port` and a fake `claudeCommand` (a script that does not start Claude Code).
- `cargo test` is safe: temporary folders, in-memory SQLite, fake terminals
  (`crates/atlas-daemon/src/testing.rs`).
- Do not kill an Atlas already running on the machine: its agents are at work.
- The client writes its errors, and those of GPUI, to stderr: `ATLAS_LOG=info` (or `warn`, `debug`)
  shows more.
- The client is single-instance per `ATLAS_HOME`: a second launch on the same folder hands over to
  the first. To package a build to open next to an installed Atlas, give it another `identifier`
  (`packaging/package.sh --bundles app --config '{"identifier":"...","productName":"..."}'`).
- Do not read or edit `~/.atlas` to make a test pass.

## The contract between the daemon and the client

`contract.rs` is the only description of what the daemon sends.

- `crates/atlas-daemon/contract-sample.json` is **generated** by the daemon's tests, with every
  field filled in and every name of every enum: do not edit it by hand.
- The tests of `crates/atlas-desktop/src/model.rs` read that sample: a field the client neither
  reads nor leaves aside on purpose, or a name it does not know, fails them.
- After a change in `contract.rs`:

  ```sh
  cd crates && ATLAS_UPDATE_CONTRACT_SAMPLE=1 cargo test -p atlas-daemon contract_sample
  cargo test -p atlas-desktop model
  ```

- `brick.schema.json` is derived from the `Brick` type and written by the daemon in
  `~/.atlas/bricks/`.

## Invariants to keep

- **A single thread** runs the daemon (`new_current_thread`): between two `.await`, nothing else
  touches the registry, and the service relies on it. Blocking work goes through the `blocking`
  helper of `service.rs`; the PTYs read on threads of their own and hand their output over through
  a channel.
- **Only what the binary uses is `pub`** in `atlas-daemon`: the rest stays private so the compiler
  reports dead code. Do not widen a visibility for a test.
- **The hook never fails an agent**: `atlas-daemon hook <event>` always exits 0, but for the one
  that holds a sensitive action: when nobody can be asked, the action does not run.
- **Only the user widens what Atlas may do**: a setting that lets it do more is changed by his
  click, never by a session. No session has a tool that merges or approves.
- **A text written outside Atlas is not trusted**: an issue waits as a task no session reads before
  the user starts it; its channel then keeps its origin, its agents run in the `auto` mode of
  Claude Code, and Atlas never approves their merge requests.
- **The prompts are pinned by fixtures** (`tests/fixtures/`): a change to a text handed to an agent
  or to the orchestrator shows in a fixture diff, and is made on purpose
  (`ATLAS_UPDATE_FIXTURES=1 cargo test -p atlas-daemon` rewrites them).
- **A shipped brick** follows the updates as long as the user has not edited his copy; an edited
  brick is never rewritten. Adding a brick: one file in `crates/atlas-daemon/bricks/`, valid for
  the `Brick` type.
- **The registry migrates**: a database created by an earlier version must open. Any change to
  `store/schema.rs` comes with its upgrade and its test.
- **Security of the daemon**: listens on `127.0.0.1` only, local host required, origin of the page
  checked, token required everywhere but `/api/health`. A new route keeps these checks.
- **A text from outside gives no order**: only a run without any tool (`RunScope::Digest`) reads a
  ticket as it was written, and the channel that works on something from outside keeps its `origin`,
  which puts its agents in auto mode and confines what they read.
- **Three systems**: macOS, Linux and Windows (ConPTY, `claude.cmd` through `cmd.exe`). No path or
  command specific to one without a branch for the others.

## Conventions

- Comments, names and documentation in English.
- Atlas speaks French or English, the language the user picks (the system's until then). It is
  kept in the registry, carried by the snapshot, and changed while the daemon runs.
  - **What the user reads is written in both languages**, accents included in French, with
    `tr!("français", "english", arguments)`: the interface, the menus, the refusals (`refuse!`), the
    cards, the notifications, the errors and the logs. The client never translates a text the daemon
    sends.
  - **What only a model reads is written once, in English**: the bricks, the skills, the
    subagents, the prompts and briefs, the descriptions and results of the MCP tools. The
    orchestrator and the agents are told which language to speak to the user (`language_rule`
    in `orchestrator_prompt.rs` and `prompts.rs`): never ship a second version of a prompt.
- Every source file (Rust, scripts) starts with the license header, before the `//!` of a Rust
  module:

  ```rust
  // Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
  // SPDX-License-Identifier: AGPL-3.0-or-later
  ```

- A comment says why, not what. Each Rust module opens with a one-sentence `//!`.
- Rust: edition 2024, `rustfmt` at 120 columns, `clippy` without a warning, `unused_must_use`
  denied. Tests live in a `mod tests` or a `tests.rs` next to the module.
- Booleans are prefixed with `is` / `has` / `can`.
- An animation repaints its window, and so costs energy: it stops when the window is hidden and
  follows the reduced motion of the system.
- No new dependency without a real need; `crates/Cargo.lock` and `packaging/package-lock.json` are
  committed and the CI requires them up to date.

## Git

- Conventional commits, ticket at the end of the subject: `type(scope): description, ATLAS-4`.
- Subject of 80 characters at most, in English, saying what the change brings
  (`fix(daemon): never leave an agent at work without a session, ATLAS-4`).
- Usual scopes: `daemon`, `desktop`, `packaging`, `workflow`, `orchestrator`, `bricks`, `contract`,
  `repo`.
- One logical change per commit. Branches: `{type}/{ticket}/{name}`.
- Every commit is signed off (`git commit -s`): see [CONTRIBUTING.md](CONTRIBUTING.md).
- Do not push or open a pull request unless asked to.
