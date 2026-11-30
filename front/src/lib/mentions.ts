// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { AgentView, ProjectSummary } from '@/lib/contract';

const MAX_SUGGESTIONS = 6;

export interface MentionQuery {
  /** Index of the `@` in the text. */
  start: number;
  /** What the user typed after the `@`, up to the caret. */
  query: string;
}

/** What a `@` can name: an agent by its ticket ref, a project by its name. */
export type MentionTarget = { kind: 'agent'; agent: AgentView } | { kind: 'project'; project: ProjectSummary };

export type MentionSegment =
  | { type: 'text'; value: string }
  | { type: 'mention'; agent: AgentView; value: string }
  | { type: 'project'; project: ProjectSummary; value: string };

/** The mention being typed at the caret: an `@` at the start of the text or after a space, then no space. */
export function activeMentionQuery(text: string, caret: number): MentionQuery | null {
  const before = text.slice(0, caret);
  const match = /(^|\s)@([^\s@]*)$/.exec(before);
  if (!match) return null;
  const query = match[2] ?? '';
  return { start: caret - query.length - 1, query };
}

/** Agents whose ticket ref or title contains the query, ticket refs that start with it first. */
export function mentionCandidates(agents: readonly AgentView[], query: string, limit = MAX_SUGGESTIONS): AgentView[] {
  const needle = query.toLowerCase();
  const matches = agents.filter(
    (agent) => agent.ticketRef.toLowerCase().includes(needle) || agent.title.toLowerCase().includes(needle),
  );
  const rank = (agent: AgentView): number => (agent.ticketRef.toLowerCase().startsWith(needle) ? 0 : 1);
  return matches.toSorted((a, b) => rank(a) - rank(b) || a.ticketRef.localeCompare(b.ticketRef)).slice(0, limit);
}

/** Projects whose name contains the query, names that start with it first. */
export function mentionProjectCandidates(
  projects: readonly ProjectSummary[],
  query: string,
  limit = MAX_SUGGESTIONS,
): ProjectSummary[] {
  const needle = query.toLowerCase();
  const matches = projects.filter((project) => project.name.toLowerCase().includes(needle));
  const rank = (project: ProjectSummary): number => (project.name.toLowerCase().startsWith(needle) ? 0 : 1);
  return matches.toSorted((a, b) => rank(a) - rank(b) || a.name.localeCompare(b.name)).slice(0, limit);
}

/** Replaces the mention being typed with `@NAME ` and returns the new text and caret. */
export function insertMention(text: string, mention: MentionQuery, caret: number, name: string): { text: string; caret: number } {
  const inserted = `@${name} `;
  // Spaces only: a line break after the mention is the master's, and stays.
  const after = text.slice(caret).replace(/^[ \t]+/, '');
  return { text: `${text.slice(0, mention.start)}${inserted}${after}`, caret: mention.start + inserted.length };
}

/** Ids of the agents whose `@REF` token is present in the text, each once: every agent that shares a mentioned ref. */
export function mentionedAgentIds(text: string, agents: readonly AgentView[]): string[] {
  const refs = new Set(
    splitMentions(text, agents).flatMap((segment) => (segment.type === 'mention' ? [segment.agent.ticketRef.toLowerCase()] : [])),
  );
  return agents.filter((agent) => refs.has(agent.ticketRef.toLowerCase())).map((agent) => agent.id);
}

/** Names of the projects whose `@NAME` token is present in the text, each once. */
export function mentionedProjectNames(text: string, agents: readonly AgentView[], projects: readonly ProjectSummary[]): string[] {
  const found = new Set(
    splitMentions(text, agents, projects).flatMap((segment) => (segment.type === 'project' ? [segment.project.name] : [])),
  );
  return projects.filter((project) => found.has(project.name)).map((project) => project.name);
}

/** The longest start of a token that names something, giving up one trailing `.`, `-` or `_` at a time. */
function resolveToken<T>(token: string, resolve: (name: string) => T | undefined): { name: string; target: T } | null {
  for (let name = token; name !== ''; name = name.slice(0, -1)) {
    const target = resolve(name);
    if (target !== undefined) return { name, target };
    if (!/[._-]$/.test(name)) break;
  }
  return null;
}

/** What a name or a dotted name is read as in one token; a ticket ref may hold anything else (`#42`, `owner/repo#42`). */
const TOKEN_REF = /^[\w.-]+$/;

/**
 * Splits a message into plain text and the `@REF` and `@NAME` mentions of known agents and projects.
 * A token is read whole, dots included, so `@api` is never found in `@api.v2`; where a ticket ref
 * and a project name are the same, the agent wins. A ref no token can hold is looked for as it is written.
 */
export function splitMentions(
  text: string,
  agents: readonly AgentView[],
  projects: readonly ProjectSummary[] = [],
): MentionSegment[] {
  const agentByRef = new Map(agents.map((agent) => [agent.ticketRef.toLowerCase(), agent]));
  const projectByName = new Map(projects.map((project) => [project.name.toLowerCase(), project]));
  const resolve = (name: string): MentionTarget | undefined => {
    const key = name.toLowerCase();
    const agent = agentByRef.get(key);
    if (agent) return { kind: 'agent', agent };
    const project = projects.find((candidate) => candidate.name === name) ?? projectByName.get(key);
    return project && { kind: 'project', project };
  };
  // Newest first: where agents share a ref, the chip opens the same one as `agentByRef`.
  const oddRefAgents = agents
    .toReversed()
    .filter((agent) => !TOKEN_REF.test(agent.ticketRef))
    .toSorted((a, b) => b.ticketRef.length - a.ticketRef.length);
  const readMention = (rest: string): { name: string; target: MentionTarget } | null => {
    for (const agent of oddRefAgents) {
      const name = rest.slice(0, agent.ticketRef.length);
      if (name.toLowerCase() !== agent.ticketRef.toLowerCase()) continue;
      if (!/^(?:[\w-]|\.\w)/.test(rest.slice(name.length))) return { name, target: { kind: 'agent', agent } };
    }
    const token = /^[\w.-]+/.exec(rest)?.[0] ?? '';
    return resolveToken(token, resolve);
  };
  const segments: MentionSegment[] = [];
  const pattern = /(^|\s)@/g;
  let cursor = 0;
  for (const match of text.matchAll(pattern)) {
    const start = match.index + (match[1] ?? '').length;
    if (start < cursor) continue;
    const found = readMention(text.slice(start + 1));
    if (found === null) continue;
    if (start > cursor) segments.push({ type: 'text', value: text.slice(cursor, start) });
    const { name, target } = found;
    segments.push(
      target.kind === 'agent'
        ? { type: 'mention', agent: target.agent, value: `@${name}` }
        : { type: 'project', project: target.project, value: `@${name}` },
    );
    cursor = start + name.length + 1;
  }
  if (cursor < text.length) segments.push({ type: 'text', value: text.slice(cursor) });
  return segments;
}
