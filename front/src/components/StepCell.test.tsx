// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { makeAgent, makeStep } from '@/test/fixtures';
import { StepCell } from './StepCell';

afterEach(cleanup);

const now = Date.parse('2026-11-22T21:00:00.000Z');
const renderStep = (step: ReturnType<typeof makeStep>) =>
  render(<StepCell agent={makeAgent({ steps: [step] })} step={step} now={now} isDimmed={false} onOpenAgent={vi.fn()} />);

describe('StepCell', () => {
  it('draws the agent card for the current step', () => {
    renderStep(makeStep());
    expect(screen.getByRole('button', { name: /PROJ-1, proj, Export CSV/ })).toBeTruthy();
  });

  it('shows a done step with its active duration and its tokens', () => {
    renderStep(
      makeStep({
        name: 'Développement',
        state: 'done',
        startedAt: '2026-11-22T20:00:00.000Z',
        endedAt: '2026-11-22T20:30:00.000Z',
        waitMs: 10 * 60_000,
        usage: { inputTokens: 100_000, outputTokens: 50_000, cacheReadTokens: 700_000, cacheWriteTokens: 0 },
      }),
    );
    expect(screen.getByText('Développement')).toBeTruthy();
    expect(screen.getByText('20 min')).toBeTruthy();
    expect(screen.getByText('420 k').textContent).toContain('tokens');
  });

  it('opens the recap of a done step: time, model, tools and each kind of token', () => {
    renderStep(
      makeStep({
        name: 'Relecture',
        state: 'done',
        pass: 2,
        model: 'opus',
        effort: 'xhigh',
        startedAt: '2026-11-22T20:00:00.000Z',
        endedAt: '2026-11-22T20:30:00.000Z',
        waitMs: 10 * 60_000,
        usage: { inputTokens: 1200, outputTokens: 340, cacheReadTokens: 5600, cacheWriteTokens: 80 },
        toolCalls: 42,
        findings: 3,
        delivered: [
          { name: 'findings', text: '- **Majeur** : `a.ts:12`' },
          { name: 'dropped', text: 'Aucun' },
        ],
      }),
    );
    fireEvent.click(screen.getByRole('button', { name: 'Relecture, passe 2, Terminée, 20 min, 4 k tokens, en équivalent tokens d\'entrée, voir le récapitulatif' }));
    const recap = within(screen.getByRole('dialog', { name: 'Relecture' }));
    const value = (term: string) => recap.getByText(term, { selector: 'dt' }).nextElementSibling?.textContent;
    expect(value('Durée active')).toBe('20 min');
    expect(value('Attente du maître')).toBe('10 min');
    expect(value('Modèle')).toBe('opus');
    expect(value('Effort')).toBe('xhigh');
    expect(value("Appels d'outils")).toBe('42');
    expect(value('Problèmes relevés')).toBe('3');
    expect(value('Tokens en entrée')).toBe(new Intl.NumberFormat('fr-FR').format(1200));
    expect(value('Cache relu')).toBe(new Intl.NumberFormat('fr-FR').format(5600));
    expect(recap.getByText('passe 2')).toBeTruthy();
    const delivered = within(recap.getByRole('region', { name: 'Livré' }));
    expect(delivered.getAllByRole('heading').map((heading) => heading.textContent)).toEqual(['Problèmes relevés', 'Écartés']);
    expect(delivered.getByText('Majeur').tagName).toBe('STRONG');
  });

  it('says what a recap could not measure', () => {
    renderStep(makeStep({ state: 'done', startedAt: '2026-11-22T20:00:00.000Z', endedAt: '2026-11-22T20:30:00.000Z' }));
    fireEvent.click(screen.getByRole('button'));
    const recap = within(screen.getByRole('dialog'));
    expect(recap.getByText("Appels d'outils").nextElementSibling?.textContent).toBe('non mesuré');
    expect(recap.getByText('Tokens').nextElementSibling?.textContent).toBe('non mesuré');
    expect(recap.queryByText('Attente du maître')).toBeNull();
    expect(recap.queryByText('Effort')).toBeNull();
    expect(recap.queryByRole('region', { name: 'Livré' })).toBeNull();
  });

  it('leaves the tokens out when the usage is unknown', () => {
    renderStep(makeStep({ state: 'done', startedAt: '2026-11-22T20:00:00.000Z', endedAt: '2026-11-22T20:30:00.000Z' }));
    expect(screen.queryByText(/tokens/)).toBeNull();
  });

  it('labels an external step "hors Atlas" without a duration', () => {
    renderStep(makeStep({ state: 'external', startedAt: '2026-11-22T20:00:00.000Z', endedAt: '2026-11-22T20:30:00.000Z' }));
    expect(screen.getByText('hors Atlas')).toBeTruthy();
    expect(screen.queryByText(/min/)).toBeNull();
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('puts the brick name in an upcoming slot', () => {
    renderStep(makeStep({ name: 'Relecture', state: 'upcoming' }));
    expect(screen.getByText('Relecture').className).not.toContain('line-through');
  });

  it('strikes a skipped step through but keeps it visible', () => {
    renderStep(makeStep({ name: 'Plan', state: 'skipped' }));
    expect(screen.getByText('Plan').className).toContain('line-through');
  });

  it('shows the pass of a repeated step', () => {
    renderStep(makeStep({ state: 'done', pass: 2 }));
    expect(screen.getByText('passe 2')).toBeTruthy();
  });

  describe('open recap', () => {
    const openRecap = () => {
      renderStep(makeStep({ state: 'done' }));
      const brick = screen.getByRole('button', { name: /voir le récapitulatif/ });
      fireEvent.click(brick);
      return brick;
    };

    // Like the board canvas: d3-zoom keeps mousedown and mouseup from ever reaching the document.
    const makeCanvasPane = () => {
      const pane = document.body.appendChild(document.createElement('div'));
      for (const type of ['mousedown', 'mouseup']) {
        pane.addEventListener(type, (event) => event.stopImmediatePropagation());
      }
      return pane;
    };

    const clickLikeAMouse = async (target: Element) => {
      // Radix only listens for outside presses from the next tick on.
      await act(() => new Promise((resolve) => setTimeout(resolve)));
      fireEvent.pointerDown(target, { button: 0, pointerType: 'mouse' });
      fireEvent.mouseDown(target);
      fireEvent.pointerUp(target, { button: 0, pointerType: 'mouse' });
      fireEvent.mouseUp(target);
      fireEvent.click(target);
    };

    it('closes on a click on the canvas pane, which swallows the mouse events', async () => {
      openRecap();
      const pane = makeCanvasPane();
      await clickLikeAMouse(pane);
      expect(screen.queryByRole('dialog')).toBeNull();
      pane.remove();
    });

    it('closes on a click elsewhere on the page', async () => {
      openRecap();
      await clickLikeAMouse(document.body);
      expect(screen.queryByRole('dialog')).toBeNull();
    });

    it('stays open while the canvas is panned: a press that ends without a click', async () => {
      openRecap();
      const pane = makeCanvasPane();
      await act(() => new Promise((resolve) => setTimeout(resolve)));
      fireEvent.pointerDown(pane, { button: 0, pointerType: 'mouse' });
      fireEvent.mouseDown(pane);
      fireEvent.pointerUp(pane, { button: 0, pointerType: 'mouse' });
      fireEvent.mouseUp(pane);
      expect(screen.getByRole('dialog')).toBeTruthy();
      pane.remove();
    });

    it('stays open on a click inside it', async () => {
      openRecap();
      await clickLikeAMouse(within(screen.getByRole('dialog')).getByText('Modèle'));
      expect(screen.getByRole('dialog')).toBeTruthy();
    });

    // A drag that ends elsewhere: the browser sends its click to the common ancestor of both ends.
    it('stays open when a text selection started inside it ends outside', async () => {
      openRecap();
      await act(() => new Promise((resolve) => setTimeout(resolve)));
      const text = within(screen.getByRole('dialog')).getByText('Modèle');
      fireEvent.pointerDown(text, { button: 0, pointerType: 'mouse' });
      fireEvent.mouseDown(text);
      fireEvent.pointerUp(document.body, { button: 0, pointerType: 'mouse' });
      fireEvent.mouseUp(document.body);
      fireEvent.click(document.body);
      expect(screen.getByRole('dialog')).toBeTruthy();
      // A click without a press, like one from the keyboard, must not inherit that press.
      fireEvent.click(document.body);
      expect(screen.queryByRole('dialog')).toBeNull();
    });

    it('is toggled by its brick, including by what the brick holds', async () => {
      const brick = openRecap();
      await clickLikeAMouse(within(brick).getByText('Qualification'));
      expect(screen.queryByRole('dialog')).toBeNull();
      await clickLikeAMouse(brick);
      expect(screen.getByRole('dialog')).toBeTruthy();
    });

    it('closes when another brick opens its own', async () => {
      const steps = [makeStep({ state: 'done' }), makeStep({ id: 'step-2', name: 'Relecture', state: 'done' })];
      const agent = makeAgent({ steps });
      render(
        <>
          {steps.map((step) => (
            <StepCell key={step.id} agent={agent} step={step} now={now} isDimmed={false} onOpenAgent={vi.fn()} />
          ))}
        </>,
      );
      const [first, second] = screen.getAllByRole('button') as [HTMLElement, HTMLElement];
      fireEvent.click(first);
      await clickLikeAMouse(second);
      expect(screen.getAllByRole('dialog').map((dialog) => dialog.getAttribute('aria-label'))).toEqual(['Relecture']);
    });

    it('closes on Escape', () => {
      openRecap();
      fireEvent.keyDown(screen.getByRole('dialog'), { key: 'Escape' });
      expect(screen.queryByRole('dialog')).toBeNull();
    });
  });
});
