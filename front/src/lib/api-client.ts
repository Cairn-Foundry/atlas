// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ArchivedWorkflowView, BrickCacheTtlInput, BrickEnabledInput, CacheTtl, CatalogueDecision, PlanDecisionInput, DaemonHealth, Language, LanguageInput, PostMessageInput, ProjectView, ToolView, UsageReport } from '@/lib/contract';
import { daemonFetch } from '@/lib/daemon-connection';

/** A call the daemon answered with an error; `refusal` is the reason it gave, when it gave one in words. */
export class ApiError extends Error {
  readonly status: number;
  readonly refusal: string | null;

  constructor(path: string, status: number, refusal: string | null) {
    super(`${path} answered ${status}`);
    this.name = 'ApiError';
    this.status = status;
    this.refusal = refusal;
  }
}

/** The reason the daemon gave for refusing a call, null for any other failure (the daemon is unreachable). */
export function refusalOf(cause: unknown): string | null {
  return cause instanceof ApiError ? cause.refusal : null;
}

async function readRefusal(response: Response): Promise<string | null> {
  const body: unknown = await response.json().catch(() => null);
  if (typeof body === 'object' && body !== null && 'error' in body && typeof body.error === 'string') return body.error;
  return null;
}

async function postJson(path: string, body?: unknown): Promise<void> {
  const response = await daemonFetch(path, {
    method: 'POST',
    headers: body === undefined ? {} : { 'content-type': 'application/json' },
    body: body === undefined ? null : JSON.stringify(body),
  });
  if (!response.ok) {
    throw new ApiError(path, response.status, await readRefusal(response));
  }
}

async function getJson<T>(path: string): Promise<T> {
  const response = await daemonFetch(path);
  if (!response.ok) throw new ApiError(path, response.status, await readRefusal(response));
  return (await response.json()) as T;
}

/** The version of Atlas the daemon runs. */
export async function fetchVersion(): Promise<string> {
  return (await getJson<DaemonHealth>('/api/health')).version;
}

/** The state of the tools of the machine, checked by the daemon on each call: it may take a few seconds. */
export function fetchTools(): Promise<ToolView[]> {
  return getJson<ToolView[]>('/api/tools');
}

/** What the factory consumed over the last `days`, over all time when null, added up by the daemon. */
export function fetchUsage(days: number | null): Promise<UsageReport> {
  return getJson<UsageReport>(days === null ? '/api/usage' : `/api/usage?days=${days}`);
}

/** The workflows taken off the board, the most recently archived first. */
export function fetchArchivedWorkflows(): Promise<ArchivedWorkflowView[]> {
  return getJson<ArchivedWorkflowView[]>('/api/archived-workflows');
}

/** The declared projects, with the remote of each read by the daemon on each call. */
export function fetchProjects(): Promise<ProjectView[]> {
  return getJson<ProjectView[]>('/api/repos');
}

/** The notes every agent is told, whatever its project. */
export function fetchGlobalNotes(): Promise<string[]> {
  return getJson<string[]>('/api/notes');
}

export function sendOrchestratorMessage(input: PostMessageInput): Promise<void> {
  return postJson('/api/messages', input);
}

/** A POST the daemon may refuse (409); resolves to the refusal message, null when done. */
async function postRefusable(path: string): Promise<string | null> {
  const response = await daemonFetch(path, { method: 'POST' });
  if (response.ok) return null;
  if (response.status === 409) {
    const refusal = await readRefusal(response);
    if (refusal !== null) return refusal;
  }
  throw new Error(`${path} answered ${response.status}`);
}

/** Starts a new orchestrator conversation; refused while it is busy. */
export function resetOrchestrator(): Promise<string | null> {
  return postRefusable('/api/orchestrator/reset');
}

/** Gives up the orchestrator's run under way; refused once it has ended. */
export function stopOrchestratorRun(runId: string): Promise<string | null> {
  return postRefusable(`/api/orchestrator/runs/${encodeURIComponent(runId)}/stop`);
}

/** Takes back a message that waits its turn; refused once its run has started. */
export function withdrawMessage(messageId: string): Promise<string | null> {
  return postRefusable(`/api/messages/${encodeURIComponent(messageId)}/withdraw`);
}

/** Changes the language of the whole factory; the daemon then sends a fresh snapshot to every client. */
export function setLanguage(language: Language): Promise<void> {
  const input: LanguageInput = { language };
  return postJson('/api/language', input);
}

export function resumeAgent(agentId: string): Promise<void> {
  return postJson(`/api/agents/${encodeURIComponent(agentId)}/resume`);
}

export function closeAgent(agentId: string): Promise<void> {
  return postJson(`/api/agents/${encodeURIComponent(agentId)}/close`);
}

/** Closes a step that addresses MR feedback without waiting for the agent; the daemon refuses any other step. */
export function skipStep(agentId: string): Promise<void> {
  return postJson(`/api/agents/${encodeURIComponent(agentId)}/skip-step`);
}

export function archiveAgent(agentId: string): Promise<void> {
  return postJson(`/api/agents/${encodeURIComponent(agentId)}/archive`);
}

/** Puts an archived agent back on the board; its session stays closed. */
export function restoreAgent(agentId: string): Promise<void> {
  return postJson(`/api/agents/${encodeURIComponent(agentId)}/restore`);
}

/** Puts a brick out of service or back in; the daemon refuses what would break the catalogue, and says why. */
export function setBrickEnabled(brickId: string, isEnabled: boolean): Promise<void> {
  const input: BrickEnabledInput = { isEnabled };
  return postJson(`/api/bricks/${encodeURIComponent(brickId)}/enabled`, input);
}

/** Picks the prompt cache TTL of the sessions a brick opens from then on. */
export function setBrickCacheTtl(brickId: string, cacheTtl: CacheTtl): Promise<void> {
  const input: BrickCacheTtlInput = { cacheTtl };
  return postJson(`/api/bricks/${encodeURIComponent(brickId)}/cache-ttl`, input);
}

/** Applies or refuses the change to the catalogue a message proposes; the daemon checks an applied one again first. */
export function decideCatalogueChange(messageId: string, decision: CatalogueDecision): Promise<void> {
  return postJson(`/api/messages/${encodeURIComponent(messageId)}/catalogue-change`, { decision });
}

/** Approves the plan an agent waits on, or sends it back with what to change. */
export function decidePlan(agentId: string, input: PlanDecisionInput): Promise<void> {
  return postJson(`/api/agents/${encodeURIComponent(agentId)}/plan-decision`, input);
}

/** Keeps a note in the memory of a project, or of every project when `repo` is null, for future agents. */
export function saveNote(repo: string | null, note: string): Promise<void> {
  return postJson(repo === null ? '/api/notes' : `/api/repos/${encodeURIComponent(repo)}/notes`, { note });
}
