// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type * as ApiClient from '@/lib/api-client';
import type { StepUsage, UsageReport, UsageTotals } from '@/lib/contract';
import { SettingsUsage } from './SettingsUsage';

const fetchUsage = vi.fn<(days: number | null) => Promise<UsageReport>>();
vi.mock('@/lib/api-client', async (importOriginal) => ({
  ...(await importOriginal<typeof ApiClient>()),
  fetchUsage: (days: number | null) => fetchUsage(days),
}));

afterEach(() => {
  cleanup();
  fetchUsage.mockReset();
});

function tokens(inputTokens: number): StepUsage {
  return { inputTokens, outputTokens: 2000, cacheReadTokens: 3000, cacheWriteTokens: 4000 };
}

const totals: UsageTotals = { tokens: tokens(1000), activeMs: 3_900_000, waitMs: 720_000, agentCount: 3 };

const emptyReport: UsageReport = {
  since: null,
  totals: { tokens: { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheWriteTokens: 0 }, activeMs: 0, waitMs: 0, agentCount: 0 },
  days: [],
  models: [],
  projects: [],
  bricks: [],
  topAgents: [],
  orchestrator: { tokens: { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheWriteTokens: 0 }, runCount: 0, durationMs: 0 },
  stepsWithoutUsage: 0,
};

const report: UsageReport = {
  ...emptyReport,
  totals,
  days: [{ key: '2026-11-03', label: '2026-11-03', totals }],
  models: [{ key: 'opus', label: 'opus', totals }],
  projects: [{ key: '/repos/shop', label: 'boutique', totals }],
  bricks: [{ key: 'plan', label: 'Plan', totals }],
  topAgents: [
    { id: 'a1', ticketRef: 'SHOP-1', title: 'Panier', repoName: 'boutique', isArchived: true, tokens: tokens(5000), activeMs: 360_000, waitMs: 60_000 },
  ],
  orchestrator: { tokens: tokens(6000), runCount: 2, durationMs: 120_000 },
  stepsWithoutUsage: 1,
};

/** The value of the tile of the totals named `label`. */
function tile(label: string): string | null | undefined {
  return screen.getAllByText(label, { selector: 'dt' })[0]?.nextElementSibling?.textContent;
}

function section(name: string): ReturnType<typeof within> {
  return within(screen.getByRole('region', { name }));
}

describe('SettingsUsage', () => {
  it('shows the totals of the period, the times apart, and each breakdown', async () => {
    fetchUsage.mockResolvedValue(report);
    render(<SettingsUsage />);
    expect(screen.getByRole('status').textContent).toBe("Chargement de l'usage...");
    await waitFor(() => expect(screen.getByRole('region', { name: 'Tokens par jour' })).toBeTruthy());
    expect(['Entrée', 'Sortie', 'Lecture cache', 'Écriture cache', 'Total des tokens'].map(tile)).toEqual(['1 k', '2 k', '3 k', '4 k', '10 k']);
    expect(['Temps actif', "Temps d'attente", 'Agents'].map(tile)).toEqual(['1 h 05', '12 min', '3']);
    expect(section('Tokens par jour').getByText(/3 nov\. 2026/)).toBeTruthy();
    expect(section('Tokens par modèle').getByText('opus')).toBeTruthy();
    expect(section('Tokens par projet').getByText('boutique')).toBeTruthy();
    expect(section('Tokens par brique').getByText('Plan')).toBeTruthy();
    expect(section('Agents qui ont consommé le plus').getByText('SHOP-1 Panier')).toBeTruthy();
    expect(section('Agents qui ont consommé le plus').getByText('boutique · Archivé · actif 6 min, attente 1 min')).toBeTruthy();
    expect(section('Orchestrateur').getByText('15 k tokens · 2 passages · durée 2 min')).toBeTruthy();
    expect(screen.getByText(/^Les tokens d'une étape n'ont pas pu être lus/)).toBeTruthy();
  });

  it('reads again when the period changes, and never shows the figures of another period', async () => {
    fetchUsage.mockResolvedValueOnce(report).mockReturnValue(new Promise(() => {}));
    render(<SettingsUsage />);
    expect(fetchUsage).toHaveBeenLastCalledWith(7);
    await waitFor(() => expect(screen.getByRole('region', { name: 'Orchestrateur' })).toBeTruthy());
    fireEvent.click(screen.getByRole('radio', { name: '30 jours' }));
    expect(fetchUsage).toHaveBeenLastCalledWith(30);
    expect(screen.queryByRole('region', { name: 'Orchestrateur' })).toBeNull();
    expect(screen.getByRole('status')).toBeTruthy();
    fireEvent.click(screen.getByRole('radio', { name: '90 jours' }));
    expect(fetchUsage).toHaveBeenLastCalledWith(90);
    fireEvent.click(screen.getByRole('radio', { name: 'Tout' }));
    expect(fetchUsage).toHaveBeenLastCalledWith(null);
    // A click on the period shown keeps it.
    fireEvent.click(screen.getByRole('radio', { name: 'Tout' }));
    expect(screen.getByRole('radio', { name: 'Tout' }).getAttribute('aria-checked')).toBe('true');
    expect(fetchUsage).toHaveBeenCalledTimes(4);
  });

  it('drops the answer of a period left before it came back', async () => {
    let answerLate: (late: UsageReport) => void = () => {};
    fetchUsage
      .mockReturnValueOnce(new Promise((resolve) => (answerLate = resolve)))
      .mockResolvedValue(emptyReport);
    render(<SettingsUsage />);
    fireEvent.click(screen.getByRole('radio', { name: '30 jours' }));
    await waitFor(() => expect(screen.getByText('Rien de compté sur cette période.')).toBeTruthy());
    await act(async () => answerLate(report));
    expect(screen.getByText('Rien de compté sur cette période.')).toBeTruthy();
    expect(screen.queryByRole('region')).toBeNull();
  });

  it('shows a period only the orchestrator consumed in, with no project, brick or agent', async () => {
    fetchUsage.mockResolvedValue({ ...report, projects: [], bricks: [], topAgents: [], stepsWithoutUsage: 0 });
    render(<SettingsUsage />);
    await waitFor(() => expect(screen.getByRole('region', { name: 'Orchestrateur' })).toBeTruthy());
    for (const name of ['Tokens par projet', 'Tokens par brique', 'Agents qui ont consommé le plus']) {
      expect(section(name).getByText('Aucun agent sur cette période.')).toBeTruthy();
    }
    expect(screen.queryByText(/n'ont pas pu être lus|n'a pas pu être lu/)).toBeNull();
  });

  it('says when the read failed, and reads again on demand', async () => {
    fetchUsage.mockRejectedValueOnce(new Error('offline')).mockResolvedValue(emptyReport);
    render(<SettingsUsage />);
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe("L'usage n'a pas pu être lu. Le daemon répond-il ?"));
    fireEvent.click(screen.getByRole('button', { name: 'Réessayer' }));
    await waitFor(() => expect(screen.getByText('Rien de compté sur cette période.')).toBeTruthy());
    expect(screen.queryByRole('alert')).toBeNull();
    expect(screen.queryByRole('region')).toBeNull();
  });
});
