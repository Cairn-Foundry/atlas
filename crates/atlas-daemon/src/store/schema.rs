// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

//! The tables of the registry, and what brings a database created by an earlier version up to date.

use rusqlite::{Connection, params};

use crate::contract::StepState;
use crate::text::to_camel_case;

use super::{NewStep, insert_steps};

pub(super) const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS agents (
  id TEXT PRIMARY KEY,
  ticket_ref TEXT NOT NULL,
  title TEXT NOT NULL,
  repo_path TEXT NOT NULL,
  worktree_path TEXT NOT NULL,
  branch TEXT NOT NULL,
  base_branch TEXT NOT NULL DEFAULT 'main',
  step_id TEXT NOT NULL,
  status TEXT NOT NULL,
  status_reason TEXT,
  step_started_at TEXT NOT NULL,
  step_wait_ms INTEGER NOT NULL DEFAULT 0,
  waiting_since TEXT,
  -- Read only to move the merge request of an earlier version into merge_requests.
  mr_url TEXT,
  live_session_id TEXT,
  approval_requested INTEGER NOT NULL DEFAULT 0,
  threshold_alerted INTEGER NOT NULL DEFAULT 0,
  note TEXT,
  stop_blocks INTEGER NOT NULL DEFAULT 0,
  owns_worktree INTEGER NOT NULL DEFAULT 1,
  archived_at TEXT,
  -- Read only to turn the feature of an earlier version into a channel.
  feature_id TEXT REFERENCES features(id),
  channel_id TEXT REFERENCES channels(id),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS channels (
  id TEXT PRIMARY KEY,
  -- Read only to retire the permanent channels of an earlier version: 'topic' for every other one.
  kind TEXT NOT NULL,
  title TEXT NOT NULL,
  is_title_chosen INTEGER NOT NULL DEFAULT 0,
  repo_path TEXT,
  ticket_ref TEXT,
  summary TEXT,
  origin TEXT,
  -- The link of the merge request a discussion is about. Such a channel is shown beside it only.
  discusses TEXT,
  session_id TEXT,
  context_tokens INTEGER NOT NULL DEFAULT 0,
  active_at TEXT NOT NULL,
  archived_at TEXT,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS cards (
  id TEXT PRIMARY KEY,
  channel_id TEXT,
  agent_id TEXT,
  kind TEXT NOT NULL,
  state TEXT NOT NULL,
  content TEXT NOT NULL,
  answer TEXT,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS cards_agent ON cards(agent_id, kind, state);
CREATE TABLE IF NOT EXISTS decisions (
  id TEXT PRIMARY KEY,
  channel_id TEXT NOT NULL,
  agent_id TEXT,
  author TEXT NOT NULL,
  subject TEXT NOT NULL,
  choice TEXT NOT NULL,
  reason TEXT,
  correction TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS decisions_channel ON decisions(channel_id);
CREATE TABLE IF NOT EXISTS planned_launches (
  id TEXT PRIMARY KEY,
  channel_id TEXT NOT NULL,
  title TEXT NOT NULL,
  input TEXT NOT NULL,
  conditions TEXT NOT NULL,
  problem TEXT,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS tasks (
  id TEXT PRIMARY KEY,
  state TEXT NOT NULL,
  repo_path TEXT,
  channel_id TEXT,
  content TEXT NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS task_comments (
  id TEXT PRIMARY KEY,
  task_id TEXT NOT NULL REFERENCES tasks(id),
  role TEXT NOT NULL,
  text TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS task_comments_task ON task_comments(task_id);
CREATE TABLE IF NOT EXISTS ticket_moves (
  url TEXT PRIMARY KEY,
  content TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS captures (
  id TEXT PRIMARY KEY,
  agent_id TEXT NOT NULL,
  screen TEXT NOT NULL,
  moment TEXT NOT NULL,
  caption TEXT NOT NULL,
  file TEXT NOT NULL,
  UNIQUE (agent_id, screen, moment)
);
CREATE TABLE IF NOT EXISTS habits (
  id TEXT PRIMARY KEY,
  content TEXT NOT NULL,
  created_at TEXT NOT NULL
);
-- The scope is '' for everywhere, 'project:<repo path>' or 'channel:<id>'.
CREATE TABLE IF NOT EXISTS settings (
  scope TEXT NOT NULL,
  key TEXT NOT NULL,
  value TEXT NOT NULL,
  PRIMARY KEY (scope, key)
);
CREATE TABLE IF NOT EXISTS setting_changes (
  id TEXT PRIMARY KEY,
  scope TEXT NOT NULL,
  key TEXT NOT NULL,
  before TEXT,
  after TEXT,
  is_undone INTEGER NOT NULL DEFAULT 0,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS features (
  id TEXT PRIMARY KEY,
  title TEXT NOT NULL,
  epic_ref TEXT,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
  id TEXT PRIMARY KEY,
  agent_id TEXT NOT NULL REFERENCES agents(id),
  role TEXT NOT NULL DEFAULT '',
  group_id TEXT NOT NULL DEFAULT '',
  model TEXT NOT NULL,
  effort TEXT,
  step_id TEXT NOT NULL,
  started_at TEXT NOT NULL,
  ended_at TEXT,
  outcome TEXT
);
CREATE TABLE IF NOT EXISTS agent_steps (
  id TEXT PRIMARY KEY,
  agent_id TEXT NOT NULL REFERENCES agents(id),
  position INTEGER NOT NULL,
  brick_id TEXT NOT NULL,
  name TEXT NOT NULL,
  model TEXT NOT NULL,
  effort TEXT,
  state TEXT NOT NULL,
  pass INTEGER NOT NULL DEFAULT 1,
  started_at TEXT,
  ended_at TEXT,
  wait_ms INTEGER NOT NULL DEFAULT 0,
  input_tokens INTEGER,
  output_tokens INTEGER,
  cache_read_tokens INTEGER,
  cache_write_tokens INTEGER,
  tool_calls INTEGER,
  output TEXT,
  session_id TEXT,
  head_sha TEXT,
  findings INTEGER,
  -- Set while what the step submitted waits for the decision of the user.
  submitted_at TEXT,
  submissions INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS agent_steps_agent ON agent_steps(agent_id, position);
CREATE TABLE IF NOT EXISTS agent_workspaces (
  id TEXT PRIMARY KEY,
  agent_id TEXT NOT NULL REFERENCES agents(id),
  repo_name TEXT NOT NULL,
  repo_path TEXT NOT NULL,
  worktree_path TEXT NOT NULL,
  branch TEXT NOT NULL,
  base_branch TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS merge_requests (
  agent_id TEXT NOT NULL REFERENCES agents(id),
  url TEXT NOT NULL,
  title TEXT,
  state TEXT,
  pipeline TEXT,
  head_sha TEXT,
  threads TEXT NOT NULL DEFAULT '[]',
  failed_jobs TEXT NOT NULL DEFAULT '[]',
  answers TEXT NOT NULL DEFAULT '{}',
  checked_at TEXT,
  read_error TEXT,
  target_branch TEXT,
  has_conflicts INTEGER NOT NULL DEFAULT 0,
  reviews TEXT NOT NULL DEFAULT '{}',
  created_at TEXT NOT NULL,
  PRIMARY KEY (agent_id, url)
);
CREATE TABLE IF NOT EXISTS merge_request_decisions (
  agent_id TEXT NOT NULL REFERENCES agents(id),
  url TEXT NOT NULL,
  content TEXT NOT NULL,
  PRIMARY KEY (agent_id, url)
);
CREATE TABLE IF NOT EXISTS orchestrator_runs (
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL,
  model TEXT NOT NULL,
  input_tokens INTEGER NOT NULL,
  output_tokens INTEGER NOT NULL,
  cache_read_tokens INTEGER NOT NULL,
  cache_write_tokens INTEGER NOT NULL,
  turns INTEGER NOT NULL,
  duration_ms INTEGER NOT NULL,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS sessions_agent ON sessions(agent_id, started_at);
CREATE TABLE IF NOT EXISTS messages (
  id TEXT PRIMARY KEY,
  role TEXT NOT NULL,
  text TEXT NOT NULL,
  agent_id TEXT,
  kind TEXT NOT NULL DEFAULT 'text',
  card TEXT,
  actions TEXT,
  -- None is the main thread.
  channel_id TEXT,
  card_id TEXT,
  suggestions TEXT,
  -- None is the user, or Atlas.
  sender TEXT,
  topic TEXT,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS broadcasts (
  id TEXT PRIMARY KEY,
  text TEXT NOT NULL,
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS deliveries (
  broadcast_id TEXT NOT NULL REFERENCES broadcasts(id),
  agent_id TEXT NOT NULL REFERENCES agents(id),
  PRIMARY KEY (broadcast_id, agent_id)
);
CREATE TABLE IF NOT EXISTS repos (
  name TEXT PRIMARY KEY,
  path TEXT NOT NULL UNIQUE,
  ticket_prefixes TEXT NOT NULL DEFAULT '[]',
  base_branch TEXT,
  notes TEXT NOT NULL DEFAULT '[]',
  created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS kv (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
";

struct LegacyStep {
    legacy_id: &'static str,
    brick_id: &'static str,
    name: &'static str,
    model: &'static str,
}

/// Steps of the single workflow Atlas had before the catalogue, for the agents created then.
const LEGACY_STEPS: [LegacyStep; 6] = [
    LegacyStep {
        legacy_id: "qualification",
        brick_id: "qualification",
        name: "Qualification",
        model: "sonnet",
    },
    LegacyStep {
        legacy_id: "plan",
        brick_id: "plan",
        name: "Plan",
        model: "opus",
    },
    LegacyStep {
        legacy_id: "implementation",
        brick_id: "implementation",
        name: "Implémentation",
        model: "sonnet",
    },
    LegacyStep {
        legacy_id: "tests",
        brick_id: "tests",
        name: "Tests",
        model: "sonnet",
    },
    LegacyStep {
        legacy_id: "review",
        brick_id: "review",
        name: "Review",
        model: "opus",
    },
    // The verification step is gone: an agent caught in it goes straight to the ship.
    LegacyStep {
        legacy_id: "verification",
        brick_id: "ship",
        name: "Ship",
        model: "sonnet",
    },
];
const LEGACY_SHIP_INDEX: usize = LEGACY_STEPS.len() - 1;

fn add_column(db: &Connection, table: &str, column: &str, definition: &str) -> rusqlite::Result<bool> {
    let columns: Vec<String> = db
        .prepare(&format!("PRAGMA table_info({table})"))?
        .query_map([], |row| row.get::<_, String>("name"))?
        .collect::<rusqlite::Result<_>>()?;
    if columns.iter().any(|existing| existing == column) {
        return Ok(false);
    }
    db.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {definition}"))?;
    Ok(true)
}

/// Gives the agents of the single workflow their own steps, at the brick matching where they were.
fn migrate_legacy_agents(db: &Connection) -> rusqlite::Result<()> {
    struct Legacy {
        id: String,
        status: String,
        step_id: String,
        step_started_at: String,
        summary: Option<String>,
    }
    let agents: Vec<Legacy> = db
        .prepare("SELECT * FROM agents WHERE id NOT IN (SELECT agent_id FROM agent_steps)")?
        .query_map([], |row| {
            Ok(Legacy {
                id: row.get("id")?,
                status: row.get("status")?,
                step_id: row.get("step_id")?,
                step_started_at: row.get("step_started_at")?,
                // Only the databases of the single workflow have this column.
                summary: row.get::<_, Option<String>>("last_summary").ok().flatten(),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    for agent in agents {
        let is_done = agent.status == "done";
        let legacy_index = LEGACY_STEPS.iter().position(|step| step.legacy_id == agent.step_id);
        let current_index = if is_done {
            LEGACY_SHIP_INDEX
        } else {
            legacy_index.unwrap_or(LEGACY_SHIP_INDEX)
        };
        let steps: Vec<NewStep> = LEGACY_STEPS
            .iter()
            .enumerate()
            .map(|(index, step)| NewStep {
                brick_id: step.brick_id.to_owned(),
                name: step.name.to_owned(),
                model: step.model.to_owned(),
                effort: None,
                state: match index.cmp(&current_index) {
                    std::cmp::Ordering::Less => StepState::External,
                    std::cmp::Ordering::Equal if is_done => StepState::Done,
                    std::cmp::Ordering::Equal => StepState::Current,
                    std::cmp::Ordering::Greater => StepState::Upcoming,
                },
                pass: 1,
            })
            .collect();
        insert_steps(db, &agent.id, &steps, 0, &agent.step_started_at)?;
        db.execute(
            "UPDATE agents SET step_id = ? WHERE id = ?",
            params![LEGACY_STEPS[current_index].brick_id, agent.id],
        )?;
        // The single summary the agent carried becomes the section of the step it came from.
        if let Some(summary) = agent.summary.filter(|_| current_index > 0) {
            let output = serde_json::json!({ "summary": summary }).to_string();
            db.execute(
                "UPDATE agent_steps SET output = ? WHERE agent_id = ? AND position = ?",
                params![output, agent.id, current_index - 1],
            )?;
        }
    }
    Ok(())
}

/// Columns and rows added after the first release, for databases created before them. In the
/// transaction of the caller: a crash between a column and the rows it fills would leave them
/// unfilled for good, since the column is then found and the fill skipped.
pub(super) fn migrate(db: &Connection) -> rusqlite::Result<()> {
    add_column(db, "agents", "base_branch", "TEXT NOT NULL DEFAULT 'main'")?;
    add_column(db, "agents", "owns_worktree", "INTEGER NOT NULL DEFAULT 1")?;
    add_column(db, "agents", "archived_at", "TEXT")?;
    add_column(db, "agents", "feature_id", "TEXT REFERENCES features(id)")?;
    add_column(db, "messages", "kind", "TEXT NOT NULL DEFAULT 'text'")?;
    add_column(db, "messages", "card", "TEXT")?;
    add_column(db, "messages", "actions", "TEXT")?;
    add_column(db, "repos", "notes", "TEXT NOT NULL DEFAULT '[]'")?;
    add_column(db, "repos", "setup", "TEXT")?;
    add_column(db, "repos", "preview", "TEXT")?;
    add_column(db, "agent_steps", "tool_calls", "INTEGER")?;
    add_column(db, "agent_steps", "effort", "TEXT")?;
    add_column(db, "sessions", "effort", "TEXT")?;
    add_column(db, "agent_steps", "submitted_at", "TEXT")?;
    add_column(db, "agent_steps", "submissions", "INTEGER NOT NULL DEFAULT 0")?;
    if add_column(db, "sessions", "group_id", "TEXT NOT NULL DEFAULT ''")? {
        // Sessions of the single workflow: authors kept one session, reviewers a fresh one per pass.
        db.execute_batch("UPDATE sessions SET group_id = CASE role WHEN 'reviewer' THEN 'review' ELSE 'build' END")?;
    }
    // The single merge request an agent had moves to the table that holds all of them.
    db.execute_batch(
        "INSERT OR IGNORE INTO merge_requests (agent_id, url, created_at)
           SELECT id, mr_url, updated_at FROM agents WHERE mr_url IS NOT NULL AND mr_url != '';
         UPDATE agents SET mr_url = NULL WHERE mr_url IS NOT NULL;",
    )?;
    add_column(db, "agents", "channel_id", "TEXT REFERENCES channels(id)")?;
    add_column(db, "messages", "channel_id", "TEXT")?;
    add_column(db, "messages", "card_id", "TEXT")?;
    add_column(db, "messages", "suggestions", "TEXT")?;
    add_column(db, "messages", "sender", "TEXT")?;
    add_column(db, "messages", "topic", "TEXT")?;
    add_column(db, "channels", "discusses", "TEXT")?;
    add_column(db, "merge_requests", "target_branch", "TEXT")?;
    add_column(db, "merge_requests", "has_conflicts", "INTEGER NOT NULL DEFAULT 0")?;
    add_column(db, "merge_requests", "reviews", "TEXT NOT NULL DEFAULT '{}'")?;
    db.execute_batch("CREATE INDEX IF NOT EXISTS messages_channel ON messages(channel_id)")?;
    forget_made_up_tickets(db)?;
    retire_upkeep_channels(db)?;
    plan_older_tasks(db)?;
    name_the_user(db)?;
    migrate_legacy_agents(db)
}

/// An earlier version called the user `master`. The quotes of a text are escaped in JSON: only the
/// field itself matches.
fn name_the_user(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        r#"UPDATE decisions SET author = 'user' WHERE author = 'master';
           UPDATE tasks SET content = replace(content, '"author":"master"', '"author":"user"')
             WHERE content LIKE '%"author":"master"%';"#,
    )
}

/// An earlier version put a task off without saying until when, and kept apart those an agent found,
/// those that came back and those Atlas could do. The plan sorts them all, but for the words of
/// someone outside, which wait for the user.
fn plan_older_tasks(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "UPDATE tasks SET content = json_set(json_remove(content, '$.isSmall'), '$.kind', 'fix')
           WHERE json_extract(content, '$.isSmall') = 1;
         UPDATE tasks SET state = CASE
             WHEN EXISTS (SELECT 1 FROM json_each(tasks.content, '$.origins') AS origin
                          WHERE json_extract(origin.value, '$.author') = 'external') THEN 'yours'
             ELSE 'planned' END
           WHERE state IN ('proposed', 'due', 'pool')
              OR (state = 'waiting' AND COALESCE(json_array_length(content, '$.conditions'), 0) = 0);",
    )
}

/// An earlier version drew a reference from the title of a work without a ticket, which ended up in
/// its commits as if it were one.
fn forget_made_up_tickets(db: &Connection) -> rusqlite::Result<()> {
    let works: Vec<(String, String, String)> = db
        .prepare("SELECT id, ticket_ref, title FROM agents WHERE ticket_ref != title")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (id, reference, title) in works {
        if to_camel_case(&title) == reference {
            db.execute("UPDATE agents SET ticket_ref = title WHERE id = ?", [id])?;
        }
    }
    Ok(())
}

/// An earlier version opened a permanent channel for each project. Those nothing happened in go, the
/// others live on as ordinary channels.
fn retire_upkeep_channels(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(
        "DROP INDEX IF EXISTS channels_upkeep;
         CREATE TEMP TABLE unused_channels AS SELECT id FROM channels WHERE kind = 'upkeep'
           AND id NOT IN (SELECT channel_id FROM messages WHERE channel_id IS NOT NULL)
           AND id NOT IN (SELECT channel_id FROM agents WHERE channel_id IS NOT NULL)
           AND id NOT IN (SELECT channel_id FROM tasks WHERE channel_id IS NOT NULL)
           AND id NOT IN (SELECT channel_id FROM planned_launches);
         DELETE FROM settings WHERE scope IN (SELECT 'channel:' || id FROM unused_channels);
         DELETE FROM channels WHERE id IN (SELECT id FROM unused_channels);
         DROP TABLE unused_channels;
         UPDATE channels SET kind = 'topic' WHERE kind = 'upkeep';",
    )?;
    // It was only on or off, on for as long as an agent worked.
    db.execute_batch(
        "UPDATE settings SET value = 'auto' WHERE key = 'machine.keepAwake' AND value = 'on';
         UPDATE setting_changes SET before = 'auto' WHERE key = 'machine.keepAwake' AND before = 'on';",
    )
}
