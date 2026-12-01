// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type * as ApiClient from '@/lib/api-client';
import type { ArchivedWorkflowView } from '@/lib/contract';
import { ArchivedWorkflows } from './ArchivedWorkflows';

const fetchArchivedWorkflows = vi.fn<() => Promise<ArchivedWorkflowView[]>>();
const restoreAgent = vi.fn<(agentId: string) => Promise<void>>();
vi.mock('@/lib/api-client', async (importOriginal) => ({
  ...(await importOriginal<typeof ApiClient>()),
  fetchArchivedWorkflows: () => fetchArchivedWorkflows(),
  restoreAgent: (agentId: string) => restoreAgent(agentId),
}));

afterEach(() => {
  cleanup();
  fetchArchivedWorkflows.mockReset();
  restoreAgent.mockReset();
});

const cart: ArchivedWorkflowView = {
  id: 'a1',
  ticketRef: 'SHOP-1',
  title: 'Panier',
  repoName: 'boutique',
  branch: 'feat/SHOP-1/panier',
  archivedAt: '2026-11-03T10:30:00.000Z',
};
const checkout: ArchivedWorkflowView = { ...cart, id: 'a2', ticketRef: 'SHOP-2', title: 'Paiement', branch: 'feat/SHOP-2/paiement' };

describe('ArchivedWorkflows', () => {
  it('lists each archived workflow with its ticket, title, project and date', async () => {
    fetchArchivedWorkflows.mockResolvedValue([cart, checkout]);
    render(<ArchivedWorkflows />);
    expect(screen.getByRole('status')).toBeTruthy();

    expect(await screen.findByText('SHOP-1 Panier')).toBeTruthy();
    expect(screen.getByText('SHOP-2 Paiement')).toBeTruthy();
    expect(screen.getAllByText('boutique')).toHaveLength(2);
    expect(screen.getAllByText(/^(Archivé le|Archived on) .*2026/)).toHaveLength(2);
  });

  it('says so when nothing was archived', async () => {
    fetchArchivedWorkflows.mockResolvedValue([]);
    render(<ArchivedWorkflows />);
    expect(await screen.findByText(/^(Aucun workflow archivé\.|No archived workflow\.)$/)).toBeTruthy();
  });

  it('shows the failure and reads again on retry', async () => {
    fetchArchivedWorkflows.mockRejectedValueOnce(new Error('down')).mockResolvedValueOnce([cart]);
    render(<ArchivedWorkflows />);
    expect(await screen.findByRole('alert')).toBeTruthy();

    fireEvent.click(screen.getByRole('button', { name: /^(Réessayer|Retry)$/ }));

    expect(await screen.findByText('SHOP-1 Panier')).toBeTruthy();
    expect(screen.queryByRole('alert')).toBeNull();
    expect(fetchArchivedWorkflows).toHaveBeenCalledTimes(2);
  });

  it('restores a workflow and drops its row', async () => {
    fetchArchivedWorkflows.mockResolvedValue([cart, checkout]);
    restoreAgent.mockResolvedValue();
    render(<ArchivedWorkflows />);
    await screen.findByText('SHOP-1 Panier');

    fireEvent.click(screen.getAllByRole('button', { name: /^(Restaurer|Restore)$/ })[0]!);

    await waitFor(() => expect(screen.queryByText('SHOP-1 Panier')).toBeNull());
    expect(restoreAgent).toHaveBeenCalledWith('a1');
    expect(screen.getByText('SHOP-2 Paiement')).toBeTruthy();
  });

  it('keeps the row and tells why when the restore fails', async () => {
    fetchArchivedWorkflows.mockResolvedValue([cart]);
    restoreAgent.mockRejectedValue(new Error('409'));
    render(<ArchivedWorkflows />);
    await screen.findByText('SHOP-1 Panier');

    fireEvent.click(screen.getByRole('button', { name: /^(Restaurer|Restore)$/ }));

    expect(await screen.findByRole('alert')).toBeTruthy();
    expect(screen.getByText('SHOP-1 Panier')).toBeTruthy();
  });

  it('filters the list by ticket, title or project as the master types', async () => {
    fetchArchivedWorkflows.mockResolvedValue([cart, checkout]);
    render(<ArchivedWorkflows />);
    await screen.findByText('SHOP-1 Panier');
    const search = screen.getByRole('searchbox');

    fireEvent.change(search, { target: { value: 'paie' } });
    expect(screen.queryByText('SHOP-1 Panier')).toBeNull();
    expect(screen.getByText('SHOP-2 Paiement')).toBeTruthy();

    fireEvent.change(search, { target: { value: 'zzz' } });
    expect(screen.getByText(/^(Aucune archive ne correspond\.|No archive matches\.)$/)).toBeTruthy();
  });
});
