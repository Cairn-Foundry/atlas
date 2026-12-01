// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { AgentStepView, AgentView, BrickSummary } from '@/lib/contract';
import { groupWorkflowLoops, type LoopItem } from '@/lib/workflow-loops';
import { MR_BRICK, REVIEW_BRICK, makeAgent, makeSteps } from '@/test/fixtures';
import { WorkflowLoop } from './WorkflowLoop';

afterEach(cleanup);

const now = Date.parse('2026-11-22T21:00:00.000Z');
const onOpenAgent = vi.fn();

function loopElement(steps: AgentStepView[], brick: BrickSummary, agent: Partial<AgentView>) {
  const [loop] = groupWorkflowLoops(steps, [brick.maxPasses === null ? { ...brick, maxPasses: 3 } : brick]);
  const item = { ...(loop as LoopItem), brick };
  return <WorkflowLoop agent={makeAgent({ steps, ...agent })} loop={item} now={now} isDimmed={false} onOpenAgent={onOpenAgent} />;
}

const renderLoop = (steps: AgentStepView[], brick = REVIEW_BRICK, agent: Partial<AgentView> = {}) => render(loopElement(steps, brick, agent));

const secondPass = () =>
  makeSteps(
    { brickId: 'review', name: 'Revue', findings: 4 },
    { brickId: 'correction', name: 'Correction' },
    { brickId: 'review', name: 'Revue', pass: 2, state: 'current' },
    { brickId: 'correction', name: 'Correction', state: 'upcoming' },
  );

const pip = (name: RegExp) => screen.getByRole('button', { name });
const card = () => screen.queryByRole('button', { name: /PROJ-1, proj, Export CSV/ });

describe('WorkflowLoop', () => {
  it('names the loop with the pass reached over the maximum, without writing it in the band', () => {
    renderLoop(secondPass());
    expect(screen.getByRole('group', { name: 'Revue, boucle, passe 2 sur 3' })).toBeTruthy();
    expect(screen.queryByText('passe 2 / 3')).toBeNull();
  });

  it('is as narrow as its cells and sits clear of the title of the row', () => {
    renderLoop(secondPass());
    const box = screen.getByRole('group', { name: /boucle/ });
    expect(box.className).toContain('md:w-min');
    expect(box.className).not.toContain('md:-mt-');
    expect(box.style.getPropertyValue('--loop-width')).toBe('');
  });

  it('keeps the band out of the intrinsic width of the box, so a long brick name cannot widen it', () => {
    renderLoop(secondPass(), { ...REVIEW_BRICK, name: 'Revue de sécurité du paiement' });
    const band = screen.getByText('Revue de sécurité du paiement').closest('div');
    expect(band?.className).toContain('md:contain-inline-size');
  });

  it('shows the pass alone when no maximum is known', () => {
    renderLoop(secondPass(), { ...REVIEW_BRICK, maxPasses: null });
    expect(screen.getByRole('group', { name: 'Revue, boucle, passe 2' })).toBeTruthy();
    expect(screen.queryByText(/passe 2 \//)).toBeNull();
    expect(screen.queryByRole('button', { name: /pas encore planifiée/ })).toBeNull();
  });

  it('gives each pass its state in its look and its label, its number alone on screen', () => {
    renderLoop(secondPass());
    expect(pip(/^passe 1, terminée, 4 problèmes$/).getAttribute('aria-current')).toBeNull();
    const current = pip(/^passe 2, en cours$/);
    expect(current.getAttribute('aria-current')).toBe('step');
    expect(current.textContent).toBe('2');
    expect(current.getAttribute('data-state-look')).toBe('current');
    expect((pip(/^passe 3, pas encore planifiée$/) as HTMLButtonElement).disabled).toBe(true);
  });

  it('tells a planned pass from a removed one, and counts neither as done', () => {
    renderLoop(makeSteps('review', { brickId: 'correction', state: 'skipped' }, { brickId: 'review', pass: 2, state: 'skipped' }));
    expect(pip(/^passe 2, retirée$/).getAttribute('data-state-look')).toBe('skipped');
    cleanup();
    renderLoop(makeSteps('review', { brickId: 'correction', state: 'current' }, { brickId: 'review', pass: 2, state: 'upcoming' }));
    expect(pip(/^passe 2, à venir$/)).toBeTruthy();
  });

  it.each([
    ['waiting', 'en attente'],
    ['blocked', 'bloqué'],
  ] as const)('keeps the card of a %s agent in the loop, and opens it', (status, word) => {
    renderLoop(secondPass(), REVIEW_BRICK, { status });
    const held = pip(new RegExp(`^passe 2, ${word}$`));
    expect(held.getAttribute('aria-current')).toBe('step');
    expect(held.getAttribute('data-state-look')).toBe('held');
    expect(held.textContent).toBe('2');
    fireEvent.click(card() as HTMLElement);
    expect(onOpenAgent).toHaveBeenCalledWith('agent-1');
  });

  it('shows the iteration in progress, and any past one on demand', () => {
    renderLoop(secondPass());
    expect(card()).toBeTruthy();
    fireEvent.click(pip(/^passe 1/));
    expect(pip(/^passe 1/).getAttribute('aria-pressed')).toBe('true');
    expect(card()).toBeNull();
    expect(screen.getAllByRole('button', { name: /voir le récapitulatif$/ })).toHaveLength(2);
  });

  it('comes back to the card as soon as the agent stops for the master', () => {
    const view = renderLoop(secondPass());
    fireEvent.click(pip(/^passe 1/));
    view.rerender(loopElement(secondPass(), REVIEW_BRICK, { status: 'waiting' }));
    expect(card()).toBeTruthy();
  });

  it('follows the iteration in progress when the loop moves on', () => {
    const view = renderLoop(secondPass());
    fireEvent.click(pip(/^passe 1/));
    const moved = secondPass().map((step) => ({ ...step, state: 'done' as const }));
    const [third] = makeSteps({ brickId: 'review', pass: 3, state: 'current' });
    view.rerender(loopElement([...moved, { ...(third as AgentStepView), id: 's4' }], REVIEW_BRICK, {}));
    expect(pip(/^passe 3, en cours$/).getAttribute('aria-pressed')).toBe('true');
  });

  it('keeps the iteration chosen while the loop stays where it is', () => {
    const view = renderLoop(secondPass());
    fireEvent.click(pip(/^passe 1/));
    view.rerender(loopElement(secondPass(), REVIEW_BRICK, { updatedAt: '2026-11-22T20:05:00.000Z' }));
    expect(pip(/^passe 1/).getAttribute('aria-pressed')).toBe('true');
    expect(card()).toBeNull();
  });

  it('offers no further pass once the budget is spent or exceeded', () => {
    renderLoop(makeSteps('review', { brickId: 'review', pass: 2 }, { brickId: 'review', pass: 3 }, { brickId: 'review', pass: 4, state: 'current' }));
    expect(screen.queryByRole('button', { name: /pas encore planifiée/ })).toBeNull();
  });

  describe('step recaps', () => {
    const steps = () =>
      makeSteps(
        { brickId: 'mr-watch', name: 'Retours', findings: 1, delivered: [{ name: 'feedback', text: 'Pipeline failed. Failed jobs:' }] },
        { brickId: 'address-threads', name: 'Traitement' },
        { brickId: 'ship', name: 'Ship' },
        { brickId: 'mr-watch', name: 'Retours', pass: 2 },
        { brickId: 'address-threads', name: 'Traitement' },
        { brickId: 'ship', name: 'Ship' },
      );

    it.each([1, 2])('opens the recap of each done step of pass %i, by click and by keyboard', (pass) => {
      renderLoop(steps(), MR_BRICK, { status: 'done' });
      fireEvent.click(pip(new RegExp(`^passe ${pass},`)));
      for (const name of ['Retours', 'Traitement', 'Ship']) {
        const brick = screen.getByRole('button', { name: new RegExp(`^${name}, .*voir le récapitulatif$`) });
        // A native button turns Enter into a click: being one, focusable, is what the keyboard needs.
        expect(brick.tagName).toBe('BUTTON');
        expect(brick.tabIndex).toBe(0);
        fireEvent.click(brick);
        expect(screen.getByRole('dialog', { name })).toBeTruthy();
        fireEvent.pointerDown(document.body);
        fireEvent.click(document.body);
        expect(screen.queryByRole('dialog')).toBeNull();
      }
    });
  });

  describe('reason of a pass', () => {
    const reasonButton = () => screen.queryByRole('button', { name: /^Relancée/ });

    it('says nothing of the first pass', () => {
      renderLoop(secondPass());
      fireEvent.click(pip(/^passe 1/));
      expect(reasonButton()).toBeNull();
    });

    it.each([
      ['reported no finding', { findings: 0 }, {}],
      ['reported nothing', { findings: null }, {}],
      ['was done outside Atlas, with no recap to open', { findings: 3, state: 'external' as const }, {}],
      ['is still to run', { findings: null, state: 'upcoming' as const }, { state: 'upcoming' as const }],
      ['ran for a pass since removed', { findings: 3 }, { state: 'skipped' as const }],
    ])('gives no reason when the pass before %s', (_case, before, after) => {
      renderLoop(makeSteps({ brickId: 'review', ...before }, { brickId: 'review', pass: 2, ...after }));
      fireEvent.click(pip(/^passe 2/));
      expect(reasonButton()).toBeNull();
    });

    it('counts the findings that ran a review again, and opens the recap of the pass before', () => {
      renderLoop(secondPass());
      const button = screen.getByRole('button', { name: 'Relancée : 4 problèmes, voir le récapitulatif de la passe 1' });
      fireEvent.click(button);
      expect(within(screen.getByRole('dialog', { name: 'Revue' })).getByText('Problèmes relevés').nextElementSibling?.textContent).toBe('4');
      fireEvent.pointerDown(document.body);
      fireEvent.click(document.body);
      expect(screen.queryByRole('dialog')).toBeNull();
    });

    it.each([
      ['Pipeline failed. Failed jobs:\n- lint', 'pipeline en échec'],
      ['Threads waiting for an answer:\n- thread `a`', 'commentaires en attente'],
      ['Pipeline failed. Failed jobs:\nThreads waiting for an answer:', 'pipeline en échec, commentaires en attente'],
      ['Something else', 'Relancée : 2 retours'],
    ])('names what the merge requests answered (%s), the detail one click away', (feedback, reason) => {
      renderLoop(
        makeSteps(
          { brickId: 'mr-watch', name: 'Retours', findings: 2, delivered: [{ name: 'feedback', text: feedback }] },
          { brickId: 'mr-watch', name: 'Retours', pass: 2, state: 'current' },
        ),
        MR_BRICK,
      );
      expect(reasonButton()?.textContent).toBe(reason);
      expect(reasonButton()?.getAttribute('aria-label')).toContain(reason);
      fireEvent.click(reasonButton() as HTMLElement);
      const recap = within(screen.getByRole('dialog', { name: 'Retours' }));
      expect(recap.getByRole('region', { name: 'Livré' }).textContent).toContain(feedback.split('\n')[0]);
    });
  });
});
