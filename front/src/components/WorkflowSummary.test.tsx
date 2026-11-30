// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { archiveAgent } from '@/lib/api-client';
import type { AgentStatus } from '@/lib/contract';
import { makeAgent, makeMergeRequest } from '@/test/fixtures';
import { WorkflowSummary } from './WorkflowSummary';

vi.mock('@/lib/api-client', () => ({ archiveAgent: vi.fn() }));

beforeEach(() => {
  vi.mocked(archiveAgent).mockReset().mockResolvedValue();
});
afterEach(cleanup);

const renderSummary = (overrides: Parameters<typeof makeAgent>[0] = {}) => render(<WorkflowSummary agent={makeAgent(overrides)} />);
const value = (term: string) => screen.getByText(term, { selector: 'dt' }).nextElementSibling?.textContent;
const button = (name: string) => screen.getByRole('button', { name });
const click = (name: string) => fireEvent.click(button(name));

describe('WorkflowSummary', () => {
  it('shows the times and their total, each kind of token, the progress, the passes and the tool calls', () => {
    renderSummary({
      summary: {
        tokens: { inputTokens: 1200, outputTokens: 340, cacheReadTokens: 5600, cacheWriteTokens: 78 },
        activeMs: 50 * 60_000,
        waitMs: 25 * 60_000,
        toolCalls: 1042,
        doneStepCount: 4,
        stepCount: 7,
        loopPassCount: 2,
      },
    });
    const count = (number: number) => new Intl.NumberFormat('fr-FR').format(number);
    expect(value('Durée active')).toBe('50 min');
    expect(value("Temps d'attente")).toBe('25 min');
    expect(value('Durée totale')).toBe('1 h 15');
    expect(value('Tokens en entrée')).toBe(count(1200));
    expect(value('Tokens en sortie')).toBe('340');
    expect(value('Cache relu')).toBe(count(5600));
    expect(value('Cache écrit')).toBe('78');
    expect(value('Étapes terminées')).toBe('4 / 7');
    expect(value('Passes de boucle')).toBe('2');
    expect(value("Appels d'outils")).toBe(count(1042));
    expect(screen.getByText(/l'étape en cours n'est pas comptée/)).toBeTruthy();
  });

  it('says what was not measured instead of a zero', () => {
    renderSummary();
    for (const term of ['Durée active', "Temps d'attente", 'Durée totale', 'Tokens', "Appels d'outils"]) {
      expect(value(term)).toBe('non mesuré');
    }
  });

  it('lists each merge request with its state, pipeline and link, and says so when there is none', () => {
    const { unmount } = renderSummary({
      mergeRequests: [
        makeMergeRequest({ state: 'merged' }),
        makeMergeRequest({ url: 'https://gitlab.com/team/api/-/merge_requests/3', project: 'team/api', number: 3, pipeline: 'failed' }),
      ],
    });
    const list = within(screen.getByRole('region', { name: 'Merge requests' }));
    expect(list.getByText('Mergée')).toBeTruthy();
    expect(list.getByText('Pipeline en échec')).toBeTruthy();
    expect(list.getAllByRole('link').map((link) => link.getAttribute('href'))).toEqual([
      'https://gitlab.com/team/proj/-/merge_requests/12',
      'https://gitlab.com/team/api/-/merge_requests/3',
    ]);
    unmount();
    renderSummary();
    expect(screen.getByText('Aucune MR')).toBeTruthy();
  });

  it('archives a finished workflow in one click', () => {
    renderSummary({ status: 'done' });
    click('Archiver');
    expect(archiveAgent).toHaveBeenCalledExactlyOnceWith('agent-1');
  });

  it.each<AgentStatus>(['working', 'waiting', 'blocked'])('asks to confirm before archiving a %s workflow, and cancelling calls nothing', (status) => {
    renderSummary({ status });
    click('Archiver');
    const confirmation = screen.getByRole('group', { name: "Confirmer l'archivage" });
    expect(confirmation.textContent).toMatch(/session sera fermée.*plan ou une validation.*rejeté.*quittera le board.*branche et le dossier sont conservés/);
    expect(document.activeElement).toBe(button('Annuler'));
    click('Annuler');
    expect(screen.queryByRole('group', { name: "Confirmer l'archivage" })).toBeNull();
    expect(document.activeElement).toBe(button('Archiver'));
    expect(archiveAgent).not.toHaveBeenCalled();
    click('Archiver');
    expect(archiveAgent).not.toHaveBeenCalled();
    click('Archiver');
    expect(archiveAgent).toHaveBeenCalledExactlyOnceWith('agent-1');
  });

  it('says in place that the archiving failed, and tries again', async () => {
    vi.mocked(archiveAgent).mockRejectedValueOnce(new Error('409'));
    renderSummary({ status: 'blocked' });
    click('Archiver');
    click('Archiver');
    fireEvent.click(await screen.findByRole('button', { name: 'Échec, réessayer' }));
    expect(archiveAgent).toHaveBeenCalledTimes(2);
    await waitFor(() => expect(button('Archiver')).toHaveProperty('disabled', true));
  });
});
