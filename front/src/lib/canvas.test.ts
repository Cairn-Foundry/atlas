// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { describe, expect, it } from 'vitest';
import { MR_BRICK, REVIEW_BRICK, makeAgent, makeStep, makeSteps } from '@/test/fixtures';
import {
  COLUMN_GAP,
  COLUMN_WIDTH,
  FRAME_HEADER_HEIGHT,
  FRAME_MIN_CONTENT_WIDTH,
  FRAME_PADDING,
  GROUP_GAP,
  LOOP_BAND_HEIGHT,
  LOOP_BORDER,
  LOOP_CELL_GAP,
  LOOP_EXTRA_HEIGHT,
  LOOP_PADDING,
  LOOP_TOP_OFFSET,
  MIN_ZOOM,
  ROW_GAP,
  ROW_HEIGHT,
  VIEW_MARGIN,
  fitViewport,
  initialViewport,
  layoutBoard,
  loopWidth,
  rowSize,
} from './canvas';

describe('layoutBoard', () => {
  const steps = (count: number) => Array.from({ length: count }, (_, index) => makeStep({ id: `s${index}` }));
  const pay = { id: 'pay', title: 'Paiement', epicRef: null };
  const none = new Set<string>();

  it('stacks the rows top to bottom in the given order, steps aligned at x 0', () => {
    const layout = layoutBoard([{ feature: null, agents: [makeAgent({ id: 'a' }), makeAgent({ id: 'b' })] }], none, []);
    expect(layout.rows.map((row) => row.position)).toEqual([
      { x: 0, y: 0 },
      { x: 0, y: ROW_HEIGHT + ROW_GAP },
    ]);
    expect(layout.frames).toEqual([]);
  });

  it('sizes each row from its own number of steps', () => {
    const layout = layoutBoard([{ feature: null, agents: [makeAgent({ id: 'a', steps: steps(2) }), makeAgent({ id: 'b', steps: steps(5) })] }], none, []);
    expect(layout.rows.map((row) => row.width)).toEqual([2 * COLUMN_WIDTH + COLUMN_GAP, 5 * COLUMN_WIDTH + 4 * COLUMN_GAP]);
    expect(layout.bounds).toEqual({ x: 0, y: 0, width: 5 * COLUMN_WIDTH + 4 * COLUMN_GAP, height: 2 * ROW_HEIGHT + ROW_GAP });
  });

  it('counts the agent card as one more cell when no step is current', () => {
    const done = [makeStep({ id: 'a', state: 'done' }), makeStep({ id: 'b', state: 'done' })];
    expect(rowSize(makeAgent({ steps: done }), []).columnCount).toBe(3);
    expect(rowSize(makeAgent({ steps: steps(2) }), []).columnCount).toBe(2);
    expect(layoutBoard([{ feature: null, agents: [makeAgent({ steps: done })] }], none, []).rows[0]?.width).toBe(3 * COLUMN_WIDTH + 2 * COLUMN_GAP);
  });

  it('frames a feature around its rows, under its header, and puts the next group below it', () => {
    const layout = layoutBoard(
      [
        { feature: pay, agents: [makeAgent({ id: 'a', steps: steps(3) }), makeAgent({ id: 'b', steps: steps(2) })] },
        { feature: null, agents: [makeAgent({ id: 'c' })] },
      ],
      none,
      [],
    );
    const frameHeight = FRAME_HEADER_HEIGHT + 2 * ROW_HEIGHT + ROW_GAP + FRAME_PADDING;
    expect(layout.frames).toEqual([
      { id: 'pay', position: { x: -FRAME_PADDING, y: 0 }, width: 3 * COLUMN_WIDTH + 2 * COLUMN_GAP + 2 * FRAME_PADDING, height: frameHeight },
    ]);
    expect(layout.rows.map((row) => [row.id, row.position.y])).toEqual([
      ['a', FRAME_HEADER_HEIGHT],
      ['b', FRAME_HEADER_HEIGHT + ROW_HEIGHT + ROW_GAP],
      ['c', frameHeight + GROUP_GAP],
    ]);
    expect(layout.bounds.x).toBe(-FRAME_PADDING);
    expect(layout.bounds.height).toBe(frameHeight + GROUP_GAP + ROW_HEIGHT);
  });

  it('keeps a frame wide enough for its header, and draws only the header of a collapsed feature', () => {
    const groups = [{ feature: pay, agents: [makeAgent({ id: 'a', steps: steps(1) })] }];
    expect(layoutBoard(groups, none, []).frames[0]?.width).toBe(FRAME_MIN_CONTENT_WIDTH + 2 * FRAME_PADDING);
    const collapsed = layoutBoard(groups, new Set(['pay']), []);
    expect(collapsed.rows).toEqual([]);
    expect(collapsed.frames[0]?.height).toBe(FRAME_HEADER_HEIGHT);
  });

  describe('with workflow loops', () => {
    const bricks = [REVIEW_BRICK, MR_BRICK];
    const reviewed = makeSteps('plan', 'review', 'correction', 'review', 'correction', { brickId: 'review', state: 'current' });
    const watched = makeSteps('review', 'correction', 'ship', 'mr-watch', 'address-threads', 'ship', 'mr-watch');

    it('counts a loop as the columns of one iteration, however many passes it ran', () => {
      expect(rowSize(makeAgent({ steps: reviewed }), bricks).columnCount).toBe(1 + 2);
      // A review loop of one pass and its correction, the ship, the loop on the merge requests and the closing card.
      expect(rowSize(makeAgent({ steps: watched }), bricks).columnCount).toBe(2 + 1 + 3 + 1);
    });

    it('grows only the rows that hold a loop, and stacks them without overlap', () => {
      const agents = [makeAgent({ id: 'a', steps: reviewed }), makeAgent({ id: 'b' }), makeAgent({ id: 'c', steps: watched })];
      const layout = layoutBoard([{ feature: null, agents }], none, bricks);
      const tall = ROW_HEIGHT + LOOP_EXTRA_HEIGHT;
      expect(layout.rows.map((row) => [row.position.y, row.height])).toEqual([
        [0, tall],
        [tall + ROW_GAP, ROW_HEIGHT],
        [tall + ROW_HEIGHT + 2 * ROW_GAP, tall],
      ]);
      // A plain step, a gap, then the box of a loop of two columns.
      expect(layout.rows[0]?.width).toBe(COLUMN_WIDTH + COLUMN_GAP + loopWidth(2));
      expect(layout.bounds.height).toBe(2 * tall + ROW_HEIGHT + 2 * ROW_GAP);
    });

    it('sizes a loop like its box: columns, gaps, padding and borders', () => {
      expect(loopWidth(2)).toBe(2 * COLUMN_WIDTH + LOOP_CELL_GAP + 2 * (LOOP_PADDING + LOOP_BORDER));
      expect(rowSize(makeAgent({ steps: watched }), bricks).width).toBe(
        loopWidth(2) + COLUMN_GAP + COLUMN_WIDTH + COLUMN_GAP + loopWidth(3) + COLUMN_GAP + COLUMN_WIDTH,
      );
      // The cells of the row are pushed down by the box's border and padding, the box and its band come under them.
      expect(LOOP_EXTRA_HEIGHT).toBe(LOOP_TOP_OFFSET + LOOP_PADDING + LOOP_BAND_HEIGHT + LOOP_BORDER);
    });

    it('keeps the frame of a folded feature as wide as its loops need', () => {
      const groups = [{ feature: pay, agents: [makeAgent({ id: 'a', steps: watched })] }];
      const folded = layoutBoard(groups, new Set(['pay']), bricks);
      expect(folded.frames[0]?.width).toBe(layoutBoard(groups, none, bricks).frames[0]?.width);
      expect(folded.frames[0]?.height).toBe(FRAME_HEADER_HEIGHT);
    });

    it('sums the heights of its rows in the frame of a feature', () => {
      const agents = [makeAgent({ id: 'a', steps: reviewed }), makeAgent({ id: 'b' })];
      const layout = layoutBoard([{ feature: pay, agents }, { feature: null, agents: [makeAgent({ id: 'c' })] }], none, bricks);
      const frameHeight = FRAME_HEADER_HEIGHT + 2 * ROW_HEIGHT + LOOP_EXTRA_HEIGHT + ROW_GAP + FRAME_PADDING;
      expect(layout.frames[0]?.height).toBe(frameHeight);
      expect(layout.rows.at(-1)?.position.y).toBe(frameHeight + GROUP_GAP);
    });
  });

  it('gives an empty board empty bounds', () => {
    expect(layoutBoard([], none, []).bounds).toEqual({ x: 0, y: 0, width: 0, height: 0 });
  });
});

describe('initialViewport', () => {
  it('shows everything at zoom 1 when it fits', () => {
    expect(initialViewport(600, 1200)).toEqual({ x: VIEW_MARGIN, y: VIEW_MARGIN * 0.75, zoom: 1 });
  });

  it('zooms out to fit, but never below a readable zoom', () => {
    expect(initialViewport(1600, 1424).zoom).toBeCloseTo(0.85);
    expect(initialViewport(1000, 946).zoom).toBeCloseTo(0.85);
    expect(initialViewport(1000, 996).zoom).toBeCloseTo(0.9);
  });

  it('keeps the margin left of a frame that reaches out of the rows', () => {
    expect(initialViewport(600, 1200, -FRAME_PADDING).x).toBe(VIEW_MARGIN + FRAME_PADDING);
  });
});

describe('fitViewport', () => {
  const board = { x: 0, y: 0, width: 1600, height: 700 };

  it('keeps the margin on both sides and centres the board', () => {
    const view = fitViewport(board, 1080, 836);
    expect(view.zoom).toBeCloseTo((1080 - 2 * VIEW_MARGIN) / 1600);
    const left = view.x;
    const right = 1080 - (view.x + board.width * view.zoom);
    expect(left).toBeCloseTo(VIEW_MARGIN);
    expect(right).toBeCloseTo(VIEW_MARGIN);
  });

  it('never zooms in past 1, and centres a small board', () => {
    const view = fitViewport({ x: 0, y: 0, width: 400, height: 300 }, 1080, 836);
    expect(view.zoom).toBe(1);
    expect(view.x).toBeCloseTo(340);
  });

  it('accounts for the bounds origin and the zoom floor', () => {
    expect(fitViewport({ x: 100, y: 20, width: 100000, height: 700 }, 1080, 836).zoom).toBe(MIN_ZOOM);
    const view = fitViewport({ x: 100, y: 20, width: 400, height: 300 }, 1080, 836);
    expect(view.x).toBeCloseTo(240);
    expect(view.y).toBeCloseTo(VIEW_MARGIN * 0.75 - 20);
  });
});
