# AGENTS.md

What an agent (or a human) must know before changing Atlas. The [README](README.md) covers its setup
and its configuration, [docs/](docs/README.md) what it is and why; this file describes how to work in
it.

All the Rust lives in `crates/` (one Cargo workspace): run `cargo` from there. The daemon is
`crates/atlas-daemon`, the client `crates/atlas-desktop`. `packaging/` makes the installable packages.
Each Rust module opens with a sentence that says what it holds.

## Project documentation

`docs/` holds what the code cannot say, in two parts. `docs/README.md` is the index.

- **What the project is**: its identity (`docs/project.md`), its place in the system (`docs/boundaries.md`), one page per business capability (`docs/domain/`). Read the page of the capability you work on before changing it.
- **How it was chosen to be built**: one page per architecture choice (`docs/architecture/`), with its reason and what it imposes.

### Architecture choices are binding

- Before designing or writing code, read the `docs/architecture/` pages your change touches.
- Respect what they impose, even when another way looks simpler, faster or more usual. Existing code that breaks a choice is not a precedent: report it.
- A task that cannot be done without breaking a choice: stop before writing the code, name the page and the conflict, propose the options. A human decides.
- A choice is changed only by that human decision, and its page is rewritten in the same merge request.

### What may be written in `docs/`

The default is to write nothing. A line goes in only when it is one of these:

- a change of the project's role, of what it owns or delegates, or of how it exchanges with others
- a business rule that will still hold after the next feature
- a business decision taken and validated, with its reason
- an architecture choice, only when all three are true: another way was really possible, the code does not show why this one was taken, and someone unaware of the reason could undo it and cause harm

What never goes in `docs/`:

- what reading the code explains: how a mechanism works, the steps the code runs, file paths, classes, routes, tables, columns, variables, values, lists of codes or statuses
- a framework default, a common good practice, a coding convention (conventions go in this file)
- a discussion, a meeting note, a plan, a progress state, a TODO, an open question
- history: dates, ticket keys, "was X before", superseded decisions
- anything that would change when a feature ships

### How it changes

- Each decision has one home: the whole project's identity or limits in `docs/project.md` or `docs/boundaries.md`, a business capability in its `docs/domain/` page, a technical choice in its `docs/architecture/` page. There is no decision log.
- An agent never edits `docs/` on its own initiative: it proposes the change in its answer, a human validates it, and the edit ships in the same merge request as the code it describes.
- Before adding a line, look for the one it replaces. A decision that changes is rewritten in place, one that no longer holds is deleted; git keeps the history.
- A rule is checked against what the code does, failure path included, never against a comment. A fact lives in one page; the others link to it.
- When the code contradicts `docs/`, say so; fix neither side silently.
- No other documentation file is created in this repository: `docs/` for what and why, this file for how to work, `README.md` for setup.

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

Why the packages and the manifest keep their format, and why the beta has a feed of its own, is in
[docs/architecture/updates.md](docs/architecture/updates.md).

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

Updates are built in when the repository holds the secret `TAURI_SIGNING_PRIVATE_KEY` (and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`) and the variable `ATLAS_UPDATE_PUBKEY`: the release job
compiles the endpoint (`ATLAS_UPDATE_ENDPOINT`) and the public key into the client, signs the bundles
and publishes the manifest, `latest.json` for the stable version and `latest-beta.json` on the branch
`beta-feed` for the beta. Without the key and the variable, as in a fork, the build of either channel
looks for no update. The manifest carries no notes: the application links to the page of the release.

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

- **A single thread** runs the daemon (`new_current_thread`). Blocking work goes through the
  `blocking` helper of `service.rs`. Why: [concurrency](docs/architecture/concurrency.md).
- **Only what the binary uses is `pub`** in `atlas-daemon`: the rest stays private so the compiler
  reports dead code. Do not widen a visibility for a test.
- **The hook never fails an agent**: `atlas-daemon hook <event>` always exits 0, but for the one
  that holds a sensitive action ([autonomy](docs/domain/autonomy.md)).
- **A new route** keeps the checks of host, origin and token
  ([session rights](docs/architecture/session-rights.md)).
- **A text written outside Atlas** follows [outside text](docs/architecture/outside-text.md).
- **The prompts are pinned by fixtures** (`tests/fixtures/`): a change to a text handed to an agent
  or to the orchestrator shows in a fixture diff, and is made on purpose
  (`ATLAS_UPDATE_FIXTURES=1 cargo test -p atlas-daemon` rewrites them).
- **Adding a brick**: one file in `crates/atlas-daemon/bricks/`, valid for the `Brick` type.
- **The registry migrates**: a database created by an earlier version must open. Any change to
  `store/schema.rs` comes with its upgrade and its test.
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
- An animation stops when the window is hidden and follows the reduced motion of the system
  ([native client](docs/architecture/native-client.md)).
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
