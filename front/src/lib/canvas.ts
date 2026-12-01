// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { AgentView, BrickSummary } from '@/lib/contract';
import type { BoardGroup } from './board';
import { currentStep } from './steps';
import { groupWorkflowLoops, loopColumnCount } from './workflow-loops';

export const COLUMN_WIDTH = 208;
export const COLUMN_GAP = 24;
/** Row header (24) + gap (8) + card (104). */
export const ROW_HEIGHT = 136;
/** Space between a loop's frame and its cells, and between the cells and its band. */
export const LOOP_PADDING = 8;
export const LOOP_BAND_HEIGHT = 36;
export const LOOP_BORDER = 1;
/** Space between two cells inside a loop's box. */
export const LOOP_CELL_GAP = 10;
/** What a loop's border and padding put above its cells: the plain cells of its row are pushed down by as much. */
export const LOOP_TOP_OFFSET = LOOP_BORDER + LOOP_PADDING;
/** What a loop adds to the height of its row: above and under the cells, its borders included. */
export const LOOP_EXTRA_HEIGHT = LOOP_TOP_OFFSET + LOOP_PADDING + LOOP_BAND_HEIGHT + LOOP_BORDER;
export const ROW_GAP = 32;
/** Space between a feature's frame and its rows. */
export const FRAME_PADDING = 20;
export const FRAME_HEADER_HEIGHT = 52;
/** A frame stays wide enough for its header even around a row of one step. */
export const FRAME_MIN_CONTENT_WIDTH = 2 * COLUMN_WIDTH + COLUMN_GAP;
/** Space between two features, and between the last one and the agents of no feature. */
export const GROUP_GAP = 40;
export const MIN_ZOOM = 0.4;
/**
 * The canvas zooms through a CSS transform, which WebKit (the webview of macOS) stretches as an
 * image above 1: the text blurs. Past 1 there is nothing to gain, so the view stops there.
 */
export const MAX_ZOOM = 1;

/** Space kept between the board and the edges of the canvas when the view is framed. */
export const VIEW_MARGIN = 48;

/**
 * First view of the board: zoom 1, anchored top-left so the first steps are always in sight.
 * Any other zoom scales the text through a CSS transform and blurs it. `left` is where the
 * content starts, left of the rows when a frame surrounds them.
 */
export function initialViewport(left = 0): { x: number; y: number; zoom: number } {
  return snapViewport({ x: VIEW_MARGIN - left, y: VIEW_MARGIN * 0.75, zoom: 1 });
}

/** The viewport moved to whole pixels: a fractional offset blurs every text of the canvas. */
export function snapViewport<T extends { x: number; y: number }>(viewport: T): T {
  return { ...viewport, x: Math.round(viewport.x), y: Math.round(viewport.y) };
}

export interface Bounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * "Tout afficher": the whole board, centred horizontally with VIEW_MARGIN on each side and
 * anchored to the top, never zoomed in past 1.
 */
export function fitViewport(bounds: Bounds, viewportWidth: number, viewportHeight: number): { x: number; y: number; zoom: number } {
  const fitWidth = (viewportWidth - 2 * VIEW_MARGIN) / Math.max(bounds.width, 1);
  const fitHeight = (viewportHeight - 2 * VIEW_MARGIN) / Math.max(bounds.height, 1);
  const zoom = Math.max(MIN_ZOOM, Math.min(1, fitWidth, fitHeight));
  return snapViewport({
    x: (viewportWidth - bounds.width * zoom) / 2 - bounds.x * zoom,
    y: VIEW_MARGIN * 0.75 - bounds.y * zoom,
    zoom,
  });
}

/**
 * Columns and height of an agent's row: one column per ordinary step, those of one iteration per
 * loop, and one for the agent card at the end when no step is current.
 */
export function rowSize(agent: AgentView, bricks: readonly BrickSummary[]): { columnCount: number; width: number; height: number } {
  const items = groupWorkflowLoops(agent.steps, bricks);
  const stepColumns = items.reduce((total, item) => total + (item.kind === 'loop' ? loopColumnCount(item.brick) : 1), 0);
  const hasLoop = items.some((item) => item.kind === 'loop');
  const hasCard = currentStep(agent) === undefined;
  const blockWidths = items.map((item) => (item.kind === 'loop' ? loopWidth(loopColumnCount(item.brick)) : COLUMN_WIDTH));
  if (hasCard) blockWidths.push(COLUMN_WIDTH);
  return {
    columnCount: stepColumns + (hasCard ? 1 : 0),
    width: Math.max(0, blockWidths.reduce((total, width) => total + width, 0) + Math.max(0, blockWidths.length - 1) * COLUMN_GAP),
    height: ROW_HEIGHT + (hasLoop ? LOOP_EXTRA_HEIGHT : 0),
  };
}

/** The box of a loop: its columns and the gaps between them, inside its padding and borders. */
export function loopWidth(columnCount: number): number {
  return columnCount * COLUMN_WIDTH + Math.max(0, columnCount - 1) * LOOP_CELL_GAP + 2 * (LOOP_PADDING + LOOP_BORDER);
}

export interface RowNodeLayout {
  id: string;
  position: { x: number; y: number };
  width: number;
  height: number;
}

export interface FrameLayout {
  /** Id of the feature the frame draws. */
  id: string;
  position: { x: number; y: number };
  width: number;
  height: number;
}

export interface BoardLayout {
  frames: FrameLayout[];
  /** Rows of a collapsed feature are left out: only its frame's header is drawn. */
  rows: RowNodeLayout[];
  bounds: Bounds;
}

/**
 * The groups stacked top to bottom in the given order. Every row starts at x 0 so the steps line
 * up across the board; a feature's frame reaches out left of its rows by its padding.
 */
export function layoutBoard(
  groups: readonly BoardGroup[],
  collapsedFeatureIds: ReadonlySet<string>,
  bricks: readonly BrickSummary[],
): BoardLayout {
  const frames: FrameLayout[] = [];
  const rows: RowNodeLayout[] = [];
  const stack = (agents: readonly AgentView[], top: number): { height: number; width: number } => {
    let y = top;
    let widest = 0;
    for (const agent of agents) {
      const { width, height } = rowSize(agent, bricks);
      rows.push({ id: agent.id, position: { x: 0, y }, width, height });
      y += height + ROW_GAP;
      widest = Math.max(widest, width);
    }
    return { height: y - top - ROW_GAP, width: widest };
  };
  let top = 0;
  let right = 0;
  for (const group of groups) {
    if (group.feature === null) {
      const stacked = stack(group.agents, top);
      top += stacked.height + GROUP_GAP;
      right = Math.max(right, stacked.width);
      continue;
    }
    let height = FRAME_HEADER_HEIGHT;
    let widest: number;
    if (collapsedFeatureIds.has(group.feature.id)) {
      // Its rows are not drawn, but the frame keeps the width they take once unfolded.
      widest = Math.max(0, ...group.agents.map((agent) => rowSize(agent, bricks).width));
    } else {
      const stacked = stack(group.agents, top + FRAME_HEADER_HEIGHT);
      height += stacked.height + FRAME_PADDING;
      widest = stacked.width;
    }
    const width = Math.max(FRAME_MIN_CONTENT_WIDTH, widest) + 2 * FRAME_PADDING;
    frames.push({ id: group.feature.id, position: { x: -FRAME_PADDING, y: top }, width, height });
    top += height + GROUP_GAP;
    right = Math.max(right, width - FRAME_PADDING);
  }
  const left = frames.length > 0 ? -FRAME_PADDING : 0;
  return { frames, rows, bounds: { x: left, y: 0, width: right - left, height: Math.max(0, top - GROUP_GAP) } };
}
