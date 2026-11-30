// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { AgentStepView, AgentView, BrickSummary, MergeRequestView } from '@/lib/contract';

export function makeStep(overrides: Partial<AgentStepView> = {}): AgentStepView {
  return {
    id: 'step-1',
    brickId: 'qualification',
    name: 'Qualification',
    state: 'current',
    pass: 1,
    model: 'sonnet',
    effort: null,
    startedAt: '2026-11-22T20:00:00.000Z',
    endedAt: null,
    waitMs: 0,
    usage: null,
    toolCalls: null,
    findings: null,
    delivered: [],
    ...overrides,
  };
}

export function makeAgent(overrides: Partial<AgentView> = {}): AgentView {
  return {
    id: 'agent-1',
    ticketRef: 'PROJ-1',
    title: 'Export CSV',
    repoName: 'proj',
    repoPath: '/repo',
    worktreePath: '/worktrees/proj-1',
    branch: 'feat/proj-1',
    extraRepos: [],
    stepId: 'qualification',
    steps: [makeStep()],
    summary: { tokens: null, activeMs: null, waitMs: null, toolCalls: null, doneStepCount: 0, stepCount: 1, loopPassCount: 0 },
    status: 'working',
    statusReason: null,
    stepStartedAt: '2026-11-22T20:00:00.000Z',
    waitingSince: null,
    mergeRequests: [],
    liveSessionId: 'session-1',
    report: null,
    feature: null,
    pendingPlan: null,
    createdAt: '2026-11-22T20:00:00.000Z',
    updatedAt: '2026-11-22T20:00:00.000Z',
    ...overrides,
  };
}

export function makeMergeRequest(overrides: Partial<MergeRequestView> = {}): MergeRequestView {
  return {
    url: 'https://gitlab.com/team/proj/-/merge_requests/12',
    forge: 'gitlab',
    project: 'team/proj',
    number: 12,
    title: 'feat: export CSV',
    state: 'open',
    pipeline: 'success',
    pendingThreads: 0,
    answeredThreads: 0,
    checkedAt: '2026-11-22T20:00:00.000Z',
    readError: null,
    ...overrides,
  };
}

export function makeBrick(overrides: Partial<BrickSummary> = {}): BrickSummary {
  return {
    id: 'qualification',
    name: 'Qualification',
    description: 'Lit le ticket et fixe les critères.',
    effort: null,
    cacheTtl: '1h',
    isDisabled: false,
    isWatch: false,
    maxPasses: null,
    fixedBy: [],
    ...overrides,
  };
}

export const REVIEW_BRICK = makeBrick({ id: 'review', name: 'Revue', maxPasses: 3, fixedBy: ['correction'] });
export const MR_BRICK = makeBrick({ id: 'mr-watch', name: 'Retours de MR', isWatch: true, maxPasses: 5, fixedBy: ['address-threads', 'ship'] });

/** Steps of a workflow from their brick ids, done unless said otherwise; the id of each is its position. */
export function makeSteps(...steps: (string | (Partial<AgentStepView> & { brickId: string }))[]): AgentStepView[] {
  return steps.map((step, index) => {
    const overrides = typeof step === 'string' ? { brickId: step } : step;
    return makeStep({ id: `s${index}`, name: overrides.brickId, state: 'done', ...overrides });
  });
}
