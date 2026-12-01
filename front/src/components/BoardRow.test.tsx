// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BricksContext } from '@/hooks/use-bricks';
import { MR_BRICK, REVIEW_BRICK, makeAgent, makeMergeRequest, makeStep, makeSteps } from '@/test/fixtures';
import { BoardRow } from './BoardRow';

afterEach(cleanup);

const now = Date.parse('2026-11-22T21:00:00.000Z');
const renderRow = (agent: ReturnType<typeof makeAgent>) => render(<BoardRow agent={agent} filter="all" now={now} onOpenAgent={vi.fn()} />);

describe('BoardRow', () => {
  it('ends the row of a finished agent with its card, after the last step', () => {
    const steps = [makeStep({ id: 's1', name: 'Plan', state: 'done' }), makeStep({ id: 's2', name: 'Revue', state: 'done' })];
    renderRow(makeAgent({ status: 'done', steps, mergeRequests: [makeMergeRequest()] }));
    const card = screen.getByRole('button', { name: /PROJ-1, proj, Export CSV, terminé/ });
    const lastStep = screen.getByText('Revue');
    expect(lastStep.compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('draws the card once, on the current step, when there is one', () => {
    renderRow(makeAgent());
    expect(screen.getAllByRole('button', { name: /PROJ-1, proj/ })).toHaveLength(1);
  });

  it('pushes the plain cells of a row with a loop down to the cells inside its box, and only then', () => {
    const plain = [makeStep({ id: 's1', name: 'Plan', state: 'done' })];
    renderRow(makeAgent({ steps: plain }));
    expect(screen.getByText('Plan').closest('.md\\:w-\\[208px\\]')?.className).not.toContain('md:mt-[9px]');
    cleanup();
    render(
      <BricksContext.Provider value={[REVIEW_BRICK]}>
        <BoardRow agent={makeAgent({ steps: [makeStep({ id: 's0', name: 'Plan', brickId: 'plan', state: 'done' }), ...makeSteps('review', 'correction')] })} filter="all" now={now} onOpenAgent={vi.fn()} />
      </BricksContext.Provider>,
    );
    expect(screen.getByText('Plan').closest('.md\\:w-\\[208px\\]')?.className).toContain('md:mt-[9px]');
  });

  it('gives the title its own width on the board, however few columns the workflow takes', () => {
    renderRow(makeAgent({ steps: [makeStep({ id: 's1', name: 'Plan', state: 'current' })] }));
    expect(screen.getByRole('heading', { level: 2 }).className).toContain('md:w-max');
  });

  describe('workflow summary', () => {
    const title = () => screen.getByRole('button', { name: 'PROJ-1: Export CSV' });

    it('opens from the title, a native button, and closes on Escape with the focus back on it', async () => {
      renderRow(makeAgent());
      // A native button is in the tab order, and the browser clicks it on Enter and Space.
      expect([title().tagName, title().getAttribute('type'), title().tabIndex]).toEqual(['BUTTON', 'button', 0]);
      title().focus();
      // The summary came with the agent: opening it asks the daemon for nothing.
      const request = vi.spyOn(globalThis, 'fetch');
      fireEvent.click(title());
      expect(request).not.toHaveBeenCalled();
      request.mockRestore();
      const dialog = screen.getByRole('dialog', { name: 'PROJ-1: Export CSV' });
      expect(dialog.textContent).toContain('Passes de boucle');
      fireEvent.keyDown(document.activeElement ?? dialog, { key: 'Escape' });
      expect(screen.queryByRole('dialog')).toBeNull();
      await waitFor(() => expect(document.activeElement).toBe(title()));
    });

    it('stays off the drag and pan of the canvas, and closes on a click whose mouse events the pane swallows', async () => {
      renderRow(makeAgent());
      expect(title().className).toContain('nodrag nopan');
      fireEvent.click(title());
      // Like the board canvas: d3-zoom keeps mousedown and mouseup from ever reaching the document.
      const pane = document.body.appendChild(document.createElement('div'));
      for (const type of ['mousedown', 'mouseup']) {
        pane.addEventListener(type, (event) => event.stopImmediatePropagation());
      }
      // Radix only listens for outside presses from the next tick on.
      await act(() => new Promise((resolve) => setTimeout(resolve)));
      fireEvent.pointerDown(pane, { button: 0, pointerType: 'mouse' });
      fireEvent.mouseDown(pane);
      fireEvent.mouseUp(pane);
      fireEvent.click(pane);
      expect(screen.queryByRole('dialog')).toBeNull();
      pane.remove();
    });
  });

  describe('workflow loops', () => {
    const renderWithBricks = (steps: ReturnType<typeof makeSteps>) =>
      render(
        <BricksContext value={[REVIEW_BRICK, MR_BRICK]}>
          <BoardRow agent={makeAgent({ steps, status: 'done' })} filter="all" now={now} onOpenAgent={vi.fn()} />
        </BricksContext>,
      );

    it('draws a review loop as one group among ordinary cells', () => {
      renderWithBricks(makeSteps('plan', 'review', 'correction', { brickId: 'review', pass: 2 }, 'tests'));
      const loop = screen.getByRole('group', { name: 'Revue, boucle, passe 2 sur 3' });
      for (const name of [/^plan,/, /^tests,/]) {
        expect(loop.contains(screen.getByRole('button', { name }))).toBe(false);
      }
      // One iteration at a time: the first one's cells are behind its pip.
      expect(screen.queryByRole('button', { name: /^correction,/ })).toBeNull();
    });

    it('draws each loop of a workflow apart, the first ship between them', () => {
      renderWithBricks(makeSteps('review', 'correction', 'ship', 'mr-watch', 'address-threads', 'ship'));
      const [review, watch] = screen.getAllByRole('group');
      expect(screen.getAllByRole('group')).toHaveLength(2);
      const [firstShip, secondShip] = screen.getAllByRole('button', { name: /^ship,/ }) as [HTMLElement, HTMLElement];
      expect([review, watch].some((loop) => loop?.contains(firstShip))).toBe(false);
      expect(watch?.contains(secondShip)).toBe(true);
    });
  });

  it('shows the other projects as tags next to the project name', () => {
    renderRow(makeAgent({ extraRepos: ['api', 'docs'] }));
    const heading = screen.getByRole('heading');
    expect(heading.textContent).toBe('PROJ-1: Export CSVprojapidocs');
  });

  it('names the workflow by its ticket and its title, the ticket alone when it has no title', () => {
    const { unmount } = renderRow(makeAgent());
    expect(screen.getByRole('region', { name: 'PROJ-1: Export CSV, proj' })).toBeTruthy();
    unmount();
    renderRow(makeAgent({ title: 'PROJ-1' }));
    expect(screen.getByRole('heading').textContent).toBe('PROJ-1proj');
  });
});
