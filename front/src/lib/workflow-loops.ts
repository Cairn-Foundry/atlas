// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { AgentStepView, BrickSummary } from '@/lib/contract';

/** One turn of a loop: the pass of its brick, then the steps that fix what it found. */
export interface LoopIteration {
  pass: AgentStepView;
  fixes: AgentStepView[];
}

export interface LoopItem {
  kind: 'loop';
  /** The brick that owns the loop: the review, or the watch of the merge requests. */
  brick: BrickSummary;
  iterations: [LoopIteration, ...LoopIteration[]];
}

/** What a row draws, left to right. */
export type RowItem = { kind: 'step'; step: AgentStepView } | LoopItem;

/**
 * A watch always runs again on what it finds. A review does only with a fix or another pass right
 * after it: alone, it merely reports its findings (`ReportOnly` of the daemon, workflow.rs).
 */
function canRunAgain(brick: BrickSummary, next: AgentStepView | undefined): boolean {
  return brick.isWatch || (next !== undefined && (next.brickId === brick.id || brick.fixedBy.includes(next.brickId)));
}

/**
 * The steps of a workflow with each run of passes and fixes gathered in one loop. A step whose
 * brick left the catalogue, or no longer says what fixes it, stays an ordinary step.
 */
export function groupWorkflowLoops(steps: readonly AgentStepView[], bricks: readonly BrickSummary[]): RowItem[] {
  const items: RowItem[] = [];
  let open: LoopItem | null = null;
  for (const [index, step] of steps.entries()) {
    if (open !== null && step.brickId === open.brick.id) {
      // A planned recheck the daemon replaced carries the number of the pass that took its place:
      // it is no pass of its own, and a fix planned after it belongs to that one.
      if (step.state === 'skipped' && open.iterations.at(-1)?.pass.pass === step.pass) {
        continue;
      }
      open.iterations.push({ pass: step, fixes: [] });
      continue;
    }
    if (open !== null && open.brick.fixedBy.includes(step.brickId)) {
      open.iterations.at(-1)?.fixes.push(step);
      continue;
    }
    const brick = bricks.find((candidate) => candidate.id === step.brickId);
    if (brick !== undefined && brick.maxPasses !== null && brick.fixedBy.length > 0 && canRunAgain(brick, steps[index + 1])) {
      open = { kind: 'loop', brick, iterations: [{ pass: step, fixes: [] }] };
      items.push(open);
    } else {
      open = null;
      items.push({ kind: 'step', step });
    }
  }
  return items;
}

/** Board columns a loop takes: those of one iteration, however many passes it runs. */
export function loopColumnCount(brick: BrickSummary): number {
  return 1 + brick.fixedBy.length;
}

export function iterationSteps({ pass, fixes }: LoopIteration): AgentStepView[] {
  return [pass, ...fixes];
}

/**
 * The cells of an iteration, one per column of the loop. A pass that found nothing to fix plans
 * no fix: its column shows the fix crossed out once the pass is over, still to come before.
 */
export function iterationCells(loop: LoopItem, iteration: LoopIteration): AgentStepView[] {
  const { pass, fixes } = iteration;
  const state = iterationState(iteration) === 'done' || pass.state === 'skipped' ? 'skipped' : 'upcoming';
  const missing = loop.brick.fixedBy
    .filter((brickId) => !fixes.some((fix) => fix.brickId === brickId))
    .map((brickId): AgentStepView => {
      const ran = loop.iterations.flatMap((other) => other.fixes).find((fix) => fix.brickId === brickId);
      return {
        ...pass,
        id: `${pass.id}:${brickId}`,
        brickId,
        name: ran?.name ?? brickId,
        state,
        startedAt: null,
        endedAt: null,
        waitMs: 0,
        usage: null,
        toolCalls: null,
        findings: null,
        delivered: [],
      };
    });
  return [pass, ...fixes, ...missing];
}

export type IterationState = 'done' | 'current' | 'upcoming' | 'skipped';

/** An iteration is in progress as long as the agent is on any of its steps, the fixes included. */
export function iterationState(iteration: LoopIteration): IterationState {
  if (iterationSteps(iteration).some((step) => step.state === 'current')) {
    return 'current';
  }
  const { state } = iteration.pass;
  return state === 'external' ? 'done' : state;
}

/**
 * The iteration a loop stands at: the one in progress, else the last that ran. A converged loop
 * ends on removed passes and one not reached yet only plans them: neither says where it stands.
 */
export function activeIterationIndex(iterations: readonly LoopIteration[]): number {
  const states = iterations.map(iterationState);
  const current = states.indexOf('current');
  return current >= 0 ? current : Math.max(0, states.lastIndexOf('done'));
}

/** How `feedback` of the daemon (service/merge_requests.rs) heads what a watch pass found. */
const PIPELINE_FAILED_MARKER = 'Pipeline failed.';
const THREADS_MARKER = 'Threads waiting for an answer:';

/** Why a loop ran one more pass. */
export type PassReason =
  | { kind: 'findings'; count: number | null }
  | { kind: 'feedback'; isPipelineFailed: boolean; hasThreads: boolean; count: number | null };

/** Read from the iteration before: what its pass reported. */
export function passReason(previous: LoopIteration, brick: BrickSummary): PassReason {
  const count = previous.pass.findings;
  if (!brick.isWatch) {
    return { kind: 'findings', count };
  }
  // Whole lines only: an excerpt of a thread is quoted, so it cannot pass for a heading.
  const lines = previous.pass.delivered.find((field) => field.name === 'feedback')?.text.split('\n') ?? [];
  return {
    kind: 'feedback',
    isPipelineFailed: lines.some((line) => line.startsWith(PIPELINE_FAILED_MARKER)),
    hasThreads: lines.includes(THREADS_MARKER),
    count,
  };
}
