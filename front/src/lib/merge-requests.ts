// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { AgentStepView, AgentView, BrickSummary, MergeRequestView, PipelineState } from '@/lib/contract';
import type { Messages } from './messages/fr';

/** Last part of the project path: the name a developer calls the repository by. */
export function projectName(mergeRequest: MergeRequestView): string {
  return mergeRequest.project.split('/').pop() ?? mergeRequest.project;
}

/** How each forge writes the number of a merge request: `#12` on GitHub, `!12` on GitLab. */
export function mergeRequestNumber(mergeRequest: MergeRequestView): string | null {
  if (mergeRequest.number === null) {
    return null;
  }
  return `${mergeRequest.forge === 'gitlab' ? '!' : '#'}${mergeRequest.number}`;
}

/** The repository and the number, such as `shop !12`; the host alone for a forge Atlas does not read. */
export function mergeRequestReference(mergeRequest: MergeRequestView): string {
  const number = mergeRequestNumber(mergeRequest);
  return number === null ? projectName(mergeRequest) : `${projectName(mergeRequest)} ${number}`;
}

/** Where the loop on the feedback of the merge requests stands for an agent. */
export type LoopPhase = 'watching' | 'fixing' | 'held' | 'settled' | 'exhausted';

export interface LoopView {
  phase: LoopPhase;
  /** The pass watched or fixed. */
  pass: number;
  maxPasses: number | null;
  /** What the daemon says of the watch, or why the master is needed. */
  reason: string | null;
}

/**
 * The loop of an agent whose workflow watches its merge requests, null when it does not. A step
 * between two passes fixes the feedback of the pass before it.
 */
export function mergeRequestLoop(agent: AgentView, bricks: readonly BrickSummary[]): LoopView | null {
  const watchBrick = (step: AgentStepView): BrickSummary | undefined =>
    bricks.find((brick) => brick.id === step.brickId && brick.isWatch);
  const passes = agent.steps.filter((step) => step.state !== 'skipped' && watchBrick(step) !== undefined);
  const [first] = passes;
  const last = passes.at(-1);
  if (first === undefined || last === undefined) {
    return null;
  }
  const maxPasses = watchBrick(first)?.maxPasses ?? null;
  const current = passes.find((step) => step.state === 'current');
  if (current !== undefined) {
    const isHeld = agent.status === 'blocked' || agent.status === 'waiting';
    return { phase: isHeld ? 'held' : 'watching', pass: current.pass, maxPasses, reason: agent.statusReason };
  }
  const next = passes.find((step) => step.state === 'upcoming');
  if (next !== undefined) {
    const isStarted = passes.some((step) => step.state === 'done');
    if (!isStarted) {
      return null;
    }
    return { phase: 'fixing', pass: next.pass - 1, maxPasses, reason: null };
  }
  if (last.state !== 'done') {
    return null;
  }
  return {
    phase: (last.findings ?? 0) === 0 ? 'settled' : 'exhausted',
    pass: last.pass,
    maxPasses,
    reason: null,
  };
}

/** The pipeline of the merge requests taken together, the one that needs the eye most first. */
export function worstPipeline(mergeRequests: readonly MergeRequestView[]): PipelineState | null {
  const order: PipelineState[] = ['failed', 'running', 'canceled', 'success', 'none'];
  const known = mergeRequests.map((mergeRequest) => mergeRequest.pipeline).filter((pipeline) => pipeline !== null);
  return order.find((pipeline) => known.includes(pipeline)) ?? null;
}

/** Where the reading of a merge request stands: its open threads, or why there is nothing to say yet. */
export function mergeRequestProgress(mergeRequest: MergeRequestView, text: Messages['mergeRequest']): string {
  if (mergeRequest.forge === null) return text.notFollowed;
  if (mergeRequest.checkedAt === null) return text.notRead;
  const { pendingThreads, answeredThreads } = mergeRequest;
  if (pendingThreads === 0) return answeredThreads > 0 ? text.answered(answeredThreads) : text.noThread;
  return answeredThreads > 0 ? `${text.pending(pendingThreads)}, ${text.answered(answeredThreads)}` : text.pending(pendingThreads);
}

/** How urgently a merge request needs the eye: a failed pipeline, then threads waiting, then the rest. */
function attentionRank(mergeRequest: MergeRequestView): number {
  if (mergeRequest.pipeline === 'failed' || mergeRequest.readError !== null) return 0;
  if (mergeRequest.pendingThreads > 0) return 1;
  return mergeRequest.pipeline === 'running' ? 2 : 3;
}

/** The merge requests, those that need the eye first; the order they came in otherwise. */
export function byAttention(mergeRequests: readonly MergeRequestView[]): MergeRequestView[] {
  return [...mergeRequests].sort((left, right) => attentionRank(left) - attentionRank(right));
}
