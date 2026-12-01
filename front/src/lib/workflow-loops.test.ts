// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { describe, expect, it } from 'vitest';
import { MR_BRICK, REVIEW_BRICK, makeBrick, makeSteps } from '@/test/fixtures';
import { activeIterationIndex, groupWorkflowLoops, iterationCells, iterationState, loopColumnCount, passReason, type LoopItem, type RowItem } from './workflow-loops';

const bricks = [REVIEW_BRICK, MR_BRICK, makeBrick({ id: 'correction' }), makeBrick({ id: 'ship' }), makeBrick({ id: 'address-threads' })];

/** Each item as the ids of its steps: a loop lists them iteration by iteration. */
const shape = (items: RowItem[]) =>
  items.map((item) => (item.kind === 'step' ? item.step.id : item.iterations.map(({ pass, fixes }) => [pass, ...fixes].map((step) => step.id))));

const loopOf = (...steps: Parameters<typeof makeSteps>) => groupWorkflowLoops(makeSteps(...steps), bricks)[0] as LoopItem;

describe('groupWorkflowLoops', () => {
  it('gathers the passes of a review and their corrections, leaving the other steps alone', () => {
    const items = groupWorkflowLoops(makeSteps('plan', 'review', 'correction', { brickId: 'review', pass: 2 }, 'tests'), bricks);
    expect(shape(items)).toEqual(['s0', [['s1', 's2'], ['s3']], 's4']);
  });

  it('keeps the first ship out of the merge request loop, and each later one in it', () => {
    const items = groupWorkflowLoops(makeSteps('ship', 'mr-watch', 'address-threads', 'ship', 'mr-watch', 'address-threads', 'ship', 'mr-watch'), bricks);
    expect(shape(items)).toEqual(['s0', [['s1', 's2', 's3'], ['s4', 's5', 's6'], ['s7']]]);
  });

  it('makes one element of each loop of a workflow', () => {
    const items = groupWorkflowLoops(makeSteps('review', 'correction', 'ship', 'mr-watch', 'address-threads'), bricks);
    expect(shape(items)).toEqual([[['s0', 's1']], 's2', [['s3', 's4']]]);
    // Back to back, the second loop opens as the first one closes.
    expect(shape(groupWorkflowLoops(makeSteps('review', 'correction', 'mr-watch'), bricks))).toEqual([[['s0', 's1']], [['s2']]]);
  });

  it('leaves a review that only reports an ordinary step, and loops a watch from its first pass', () => {
    expect(shape(groupWorkflowLoops(makeSteps('review'), bricks))).toEqual(['s0']);
    expect(shape(groupWorkflowLoops(makeSteps('review', 'ship', 'mr-watch'), bricks))).toEqual(['s0', 's1', [['s2']]]);
  });

  it('keeps a removed correction in its iteration, and a fix planned before the second pass', () => {
    const converged = groupWorkflowLoops(
      makeSteps('review', { brickId: 'correction', state: 'skipped' }, { brickId: 'review', pass: 2, state: 'skipped' }),
      bricks,
    );
    expect(shape(converged)).toEqual([[['s0', 's1'], ['s2']]]);
    const planned = groupWorkflowLoops(makeSteps({ brickId: 'review', state: 'current' }, { brickId: 'correction', state: 'upcoming' }), bricks);
    expect(shape(planned)).toEqual([[['s0', 's1']]]);
  });

  it('drops a recheck the numbered next pass replaced, and hands that pass its fix', () => {
    const items = groupWorkflowLoops(
      makeSteps('review', 'correction', { brickId: 'review', pass: 2 }, { brickId: 'review', pass: 2, state: 'skipped' }, 'correction'),
      bricks,
    );
    expect(shape(items)).toEqual([[['s0', 's1'], ['s2', 's4']]]);
  });

  it('leaves ordinary steps when the catalogue no longer describes the loop', () => {
    const steps = makeSteps('review', 'correction', 'review');
    for (const catalogue of [[], [makeBrick({ id: 'review', maxPasses: 3 })], [makeBrick({ id: 'review', fixedBy: ['correction'] })]]) {
      expect(shape(groupWorkflowLoops(steps, catalogue))).toEqual(['s0', 's1', 's2']);
    }
  });
});

describe('loop', () => {
  it('takes the columns of one iteration', () => {
    expect(loopColumnCount(REVIEW_BRICK)).toBe(2);
    expect(loopColumnCount(MR_BRICK)).toBe(3);
  });

  it('is in progress while the agent is on a fix, and a removed pass is not done work', () => {
    const { iterations } = loopOf('review', { brickId: 'correction', state: 'current' }, { brickId: 'review', state: 'upcoming' });
    expect(iterations.map(iterationState)).toEqual(['current', 'upcoming']);
    expect(iterationState(loopOf({ brickId: 'mr-watch', state: 'external' }).iterations[0])).toBe('done');
    expect(iterationState(loopOf({ brickId: 'mr-watch', state: 'skipped' }).iterations[0])).toBe('skipped');
  });

  it('crosses out the fix a pass that found nothing never planned, and keeps it to come before', () => {
    const cells = (...steps: Parameters<typeof makeSteps>) => {
      const loop = loopOf(...steps);
      return iterationCells(loop, loop.iterations.at(-1) ?? loop.iterations[0]).map(({ id, name, state }) => [id, name, state]);
    };
    expect(cells('review', { brickId: 'correction', name: 'Correction' }, { brickId: 'review', pass: 2 })).toEqual([
      ['s2', 'review', 'done'],
      ['s2:correction', 'Correction', 'skipped'],
    ]);
    expect(cells('review', 'correction', { brickId: 'review', pass: 2, state: 'current' })).toEqual([
      ['s2', 'review', 'current'],
      ['s2:correction', 'correction', 'upcoming'],
    ]);
  });

  it('stands at the iteration in progress, else at the last that ran', () => {
    const index = (...steps: Parameters<typeof makeSteps>) => activeIterationIndex(loopOf(...steps).iterations);
    expect(index('review', { brickId: 'review', pass: 2, state: 'current' }, { brickId: 'review', pass: 3, state: 'upcoming' })).toBe(1);
    expect(index('review', { brickId: 'review', pass: 2 }, { brickId: 'review', pass: 3, state: 'skipped' })).toBe(1);
    expect(index({ brickId: 'review', state: 'upcoming' }, { brickId: 'review', state: 'upcoming' })).toBe(0);
  });
});

describe('passReason', () => {
  const watched = (feedback: string | null, findings: number | null = 2) =>
    loopOf({ brickId: 'mr-watch', findings, delivered: feedback === null ? [] : [{ name: 'feedback', text: feedback }] }).iterations[0];

  it('counts the findings of the review before', () => {
    expect(passReason(loopOf({ brickId: 'review', findings: 4 }, 'correction').iterations[0], REVIEW_BRICK)).toEqual({ kind: 'findings', count: 4 });
  });

  it.each([
    ['a failed pipeline', '### MR\nPipeline failed. Failed jobs:\n- lint\nNo thread waits for an answer.', true, false],
    ['threads waiting', '### MR\nPipeline green.\nThreads waiting for an answer:\n- thread `a`', false, true],
    ['both', '### MR\nPipeline failed. Failed jobs:\n- lint\nThreads waiting for an answer:\n- thread `a`', true, true],
    ['a quote of the headings', '### MR\n  > Pipeline failed.\n  > Threads waiting for an answer:', false, false],
    ['neither', 'Something else', false, false],
  ])('reads %s from the feedback of the watch before', (_case, feedback, isPipelineFailed, hasThreads) => {
    expect(passReason(watched(feedback), MR_BRICK)).toEqual({ kind: 'feedback', isPipelineFailed, hasThreads, count: 2 });
  });

  it('keeps the count alone when the watch handed no feedback over', () => {
    expect(passReason(watched(null, 3), MR_BRICK)).toEqual({ kind: 'feedback', isPipelineFailed: false, hasThreads: false, count: 3 });
  });
});
