// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { act, cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type * as ApiClient from '@/lib/api-client';
import { showLanguage } from '@/lib/i18n';
import { SettingsMemory } from './SettingsMemory';

const fetchGlobalNotes = vi.fn<() => Promise<string[]>>();
vi.mock('@/lib/api-client', async (importOriginal) => ({
  ...(await importOriginal<typeof ApiClient>()),
  fetchGlobalNotes: () => fetchGlobalNotes(),
}));

afterEach(() => {
  cleanup();
  fetchGlobalNotes.mockReset();
  act(() => showLanguage('fr'));
});

describe('SettingsMemory', () => {
  it('says it is loading, then lists each global note in the stored order', async () => {
    fetchGlobalNotes.mockResolvedValue(['Le second cerveau est dans ~/notes', 'Signer chaque commit']);
    render(<SettingsMemory />);
    expect(screen.getByRole('status').textContent).toBe('Chargement de la mémoire...');
    await waitFor(() => expect(screen.getAllByRole('listitem')).toHaveLength(2));
    expect(screen.queryByRole('status')).toBeNull();
    expect(screen.getAllByRole('listitem').map((row) => row.textContent)).toEqual(['Le second cerveau est dans ~/notes', 'Signer chaque commit']);
  });

  it('says when the global memory holds nothing', async () => {
    fetchGlobalNotes.mockResolvedValue([]);
    render(<SettingsMemory />);
    await waitFor(() => expect(screen.getByText('Aucune note dans la mémoire globale.')).toBeTruthy());
    expect(screen.queryByRole('listitem')).toBeNull();
  });

  it('offers no way to change a note, and says to ask the orchestrator', async () => {
    fetchGlobalNotes.mockResolvedValue(['Signer chaque commit']);
    render(<SettingsMemory />);
    await waitFor(() => expect(screen.getByRole('listitem')).toBeTruthy());
    expect(screen.queryByRole('button')).toBeNull();
    expect(screen.queryByRole('textbox')).toBeNull();
    expect(screen.getByText(/demandez-le à l'orchestrateur/)).toBeTruthy();
    act(() => showLanguage('en'));
    expect(screen.getByText(/ask the orchestrator/)).toBeTruthy();
  });

  it('says why nothing is listed when the read fails, and reads again on demand', async () => {
    fetchGlobalNotes.mockRejectedValueOnce(new Error('offline'));
    render(<SettingsMemory />);
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe("La mémoire globale n'a pas pu être lue. Le daemon répond-il ?"));
    expect(screen.queryByRole('status')).toBeNull();
    expect(screen.queryByText('Aucune note dans la mémoire globale.')).toBeNull();

    fetchGlobalNotes.mockResolvedValueOnce(['Signer chaque commit']);
    fireEvent.click(screen.getByRole('button', { name: 'Réessayer' }));
    await waitFor(() => expect(screen.getByRole('listitem')).toBeTruthy());
    expect(screen.queryByRole('alert')).toBeNull();
  });
});
