// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type * as ApiClient from '@/lib/api-client';
import type { CacheTtl, Language, ToolView } from '@/lib/contract';
import { ApiError } from '@/lib/api-client';
import { currentLanguage, showLanguage } from '@/lib/i18n';
import { currentTheme, showTheme } from '@/lib/theme';
import { BricksContext } from '@/hooks/use-bricks';
import { makeBrick } from '@/test/fixtures';
import { SettingsDialog } from './SettingsDialog';

const setBrickEnabled = vi.fn<(brickId: string, isEnabled: boolean) => Promise<void>>();
const setBrickCacheTtl = vi.fn<(brickId: string, cacheTtl: CacheTtl) => Promise<void>>();
const setLanguage = vi.fn<(language: Language) => Promise<void>>();
const fetchTools = vi.fn<() => Promise<ToolView[]>>();
const fetchVersion = vi.fn<() => Promise<string>>();
vi.mock('@/lib/api-client', async (importOriginal) => ({
  ...(await importOriginal<typeof ApiClient>()),
  setBrickEnabled: (brickId: string, isEnabled: boolean) => setBrickEnabled(brickId, isEnabled),
  setBrickCacheTtl: (brickId: string, cacheTtl: CacheTtl) => setBrickCacheTtl(brickId, cacheTtl),
  setLanguage: (language: Language) => setLanguage(language),
  fetchTools: () => fetchTools(),
  fetchVersion: () => fetchVersion(),
  fetchProjects: () => Promise.resolve([]),
  fetchGlobalNotes: () => Promise.resolve(['Signer chaque commit']),
  fetchUsage: () => new Promise(() => {}),
}));

const tools: ToolView[] = [
  { id: 'claude', state: 'ready', detail: '2.1.0 (Claude Code)' },
  { id: 'caffeinate', state: 'unavailable', detail: null },
  { id: 'gh', state: 'ready', detail: 'github.com (octocat)' },
  { id: 'glab', state: 'signed-out', detail: null },
];

beforeEach(() => {
  fetchTools.mockResolvedValue(tools);
  fetchVersion.mockResolvedValue('0.4.0');
  setLanguage.mockResolvedValue(undefined);
});

afterEach(() => {
  cleanup();
  setBrickEnabled.mockReset();
  setBrickCacheTtl.mockReset();
  setLanguage.mockReset();
  fetchTools.mockReset();
  fetchVersion.mockReset();
  act(() => {
    showLanguage('fr');
    showTheme('light');
  });
});

const bricks = [
  makeBrick({ id: 'mr-watch', name: 'Retours de MR', isWatch: true, maxPasses: 5, cacheTtl: null }),
  makeBrick({ id: 'rapport', name: 'Rapport', isDisabled: true, effort: 'max' }),
];

function openSettings(): void {
  render(
    <BricksContext value={bricks}>
      <SettingsDialog agents={[]} projects={[]} />
    </BricksContext>,
  );
  fireEvent.click(screen.getByRole('button', { name: 'Paramètres' }));
}

/** Radix tabs move on a pointer press, not a click. */
function openTab(name: string): void {
  fireEvent.mouseDown(screen.getByRole('tab', { name }), { button: 0 });
}

describe('SettingsDialog', () => {
  it('opens on the general tab with the version of Atlas', async () => {
    openSettings();
    expect(screen.getByRole('dialog', { name: 'Paramètres' })).toBeTruthy();
    const tabs = screen.getAllByRole('tab').map((tab) => tab.textContent);
    expect(tabs).toEqual(['Général', 'Projets', 'Mémoire', 'Briques', 'Outils', 'Usage']);
    expect(screen.getByRole('tab', { name: 'Général' }).getAttribute('aria-selected')).toBe('true');
    await waitFor(() => expect(screen.getByText('Atlas 0.4.0')).toBeTruthy());
  });

  it('switches the language, each one named in its own words, and puts it back when the daemon refuses', async () => {
    openSettings();
    const english = screen.getByRole('radio', { name: 'English' });
    expect(english.getAttribute('lang')).toBe('en');
    expect(screen.getByRole('radio', { name: 'Français' }).getAttribute('aria-checked')).toBe('true');
    fireEvent.click(english);
    expect(setLanguage).toHaveBeenCalledWith('en');
    expect(currentLanguage()).toBe('en');
    expect(screen.getByRole('dialog', { name: 'Settings' })).toBeTruthy();

    setLanguage.mockRejectedValueOnce(new Error('offline'));
    fireEvent.click(screen.getByRole('radio', { name: 'Français' }));
    await waitFor(() => expect(currentLanguage()).toBe('en'));
  });

  it('switches the theme', () => {
    openSettings();
    fireEvent.click(screen.getByRole('radio', { name: 'Sombre' }));
    expect(currentTheme()).toBe('dark');
    expect(screen.getByRole('radio', { name: 'Sombre' }).getAttribute('aria-checked')).toBe('true');
    // A click on the theme in use keeps it.
    fireEvent.click(screen.getByRole('radio', { name: 'Sombre' }));
    expect(currentTheme()).toBe('dark');
  });

  it('lists the declared projects in their own tab', async () => {
    openSettings();
    openTab('Projets');
    await waitFor(() => expect(screen.getByText(/^Aucun projet déclaré/)).toBeTruthy());
  });

  it('shows the global memory in its own tab', async () => {
    openSettings();
    openTab('Mémoire');
    await waitFor(() => expect(screen.getByRole('listitem').textContent).toBe('Signer chaque commit'));
  });

  it('reads the usage in its own tab', () => {
    openSettings();
    openTab('Usage');
    expect(screen.getByRole('radio', { name: '7 jours' }).getAttribute('aria-checked')).toBe('true');
    expect(screen.getByRole('status').textContent).toBe("Chargement de l'usage...");
  });

  it('lists the bricks with whether each is in service', () => {
    openSettings();
    openTab('Briques');
    expect(screen.getByRole('switch', { name: /Retours de MR/ }).getAttribute('aria-checked')).toBe('true');
    expect(screen.getByRole('switch', { name: /Rapport/ }).getAttribute('aria-checked')).toBe('false');
    expect(screen.getByText('Exécutée par Atlas')).toBeTruthy();
  });

  it('shows the reasoning effort on the row of a brick that declares one, and on no other', () => {
    openSettings();
    openTab('Briques');
    expect(screen.getAllByText(/^Effort /).map((badge) => badge.textContent)).toEqual(['Effort max']);
    expect(screen.getByRole('switch', { name: /Rapport.*Effort max/ })).toBeTruthy();
  });

  it('asks the daemon for a brick change and shows why it refuses one', async () => {
    setBrickEnabled.mockRejectedValueOnce(new ApiError('/api/bricks/mr-watch/enabled', 422, 'le catalogue ne tiendrait plus'));
    openSettings();
    openTab('Briques');
    fireEvent.click(screen.getByRole('switch', { name: /Retours de MR/ }));
    expect(setBrickEnabled).toHaveBeenCalledWith('mr-watch', false);
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('le catalogue ne tiendrait plus'));
    // The refusal is told on the row it is about, and the switch keeps the focus.
    expect(screen.getByRole('switch', { name: /Retours de MR/ }).getAttribute('aria-describedby')).toBe('brick-mr-watch-error');
    setBrickEnabled.mockResolvedValueOnce(undefined);
    fireEvent.click(screen.getByRole('switch', { name: /Rapport/ }));
    expect(setBrickEnabled).toHaveBeenLastCalledWith('rapport', true);
    await waitFor(() => expect(screen.queryByRole('alert')).toBeNull());
  });

  it('picks the cache TTL of a brick that opens sessions, and offers none for a watch', async () => {
    setBrickCacheTtl.mockRejectedValueOnce(new ApiError('/api/bricks/rapport/cache-ttl', 422, 'brique inconnue : rapport'));
    openSettings();
    openTab('Briques');
    expect(screen.getAllByRole('radiogroup', { name: /^Durée du cache de prompt/ }).map((group) => group.getAttribute('aria-label'))).toEqual([
      'Durée du cache de prompt de la brique Rapport',
    ]);
    expect(screen.getByRole('radio', { name: '1 h' }).getAttribute('aria-checked')).toBe('true');
    // A click on the TTL in use asks for nothing.
    fireEvent.click(screen.getByRole('radio', { name: '1 h' }));
    expect(setBrickCacheTtl).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole('radio', { name: '5 min' }));
    expect(setBrickCacheTtl).toHaveBeenCalledWith('rapport', '5m');
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('brique inconnue : rapport'));
  });

  it('shows each tool as the daemon found it, with what to do when one is not ready', async () => {
    openSettings();
    openTab('Outils');
    await waitFor(() => expect(screen.getByText('2.1.0 (Claude Code)')).toBeTruthy());
    expect(screen.getByText('Détecté')).toBeTruthy();
    expect(screen.getByText('Introuvable')).toBeTruthy();
    expect(screen.getByText('github.com (octocat)')).toBeTruthy();
    expect(screen.getByText('Non connecté')).toBeTruthy();
    expect(screen.getByText('Lancez glab auth login dans un terminal.')).toBeTruthy();

    fetchTools.mockRejectedValueOnce(new Error('offline'));
    fireEvent.click(screen.getByRole('button', { name: 'Vérifier à nouveau' }));
    expect(fetchTools).toHaveBeenCalledTimes(2);
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe("La vérification n'a pas abouti. Le daemon répond-il ?"));
    // The last answer stays shown.
    expect(screen.getByText('2.1.0 (Claude Code)')).toBeTruthy();
  });
});
