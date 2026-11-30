// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type * as ApiClient from '@/lib/api-client';
import type { ProjectSummary, ProjectView } from '@/lib/contract';
import { makeAgent } from '@/test/fixtures';
import { SettingsProjects } from './SettingsProjects';

const fetchProjects = vi.fn<() => Promise<ProjectView[]>>();
vi.mock('@/lib/api-client', async (importOriginal) => ({
  ...(await importOriginal<typeof ApiClient>()),
  fetchProjects: () => fetchProjects(),
}));

afterEach(() => {
  cleanup();
  fetchProjects.mockReset();
});

const shop: ProjectView = { name: 'shop', path: '/repos/shop', remoteUrl: 'git@forge.test:team/shop.git', baseBranch: 'develop', agentCount: 2, notes: [] };
const libre: ProjectView = { name: 'libre', path: '/repos/libre', remoteUrl: null, baseBranch: null, agentCount: 0, notes: [] };
const summaries: ProjectSummary[] = [{ name: 'shop', path: '/repos/shop' }];

describe('SettingsProjects', () => {
  it('says it is loading, then lists each project with its path, remote, default branch and agents', async () => {
    fetchProjects.mockResolvedValue([shop, libre]);
    render(<SettingsProjects projects={summaries} agents={[]} />);
    expect(screen.getByRole('status').textContent).toBe('Chargement des projets...');
    await waitFor(() => expect(screen.getAllByRole('listitem')).toHaveLength(2));
    expect(screen.queryByRole('status')).toBeNull();
    const [first, second] = screen.getAllByRole('listitem').map((row) => row.textContent);
    expect(first).toBe('shop2 agentsChemin/repos/shopRemotegit@forge.test:team/shop.gitBranche par défautdevelopMémoireAucune note pour ce projet');
    expect(second).toBe("libreAucun agentChemin/repos/libreRemoteAucun remote originBranche par défautLa branche extraite dans le dépôtMémoireAucune note pour ce projet");
  });

  it('shows the memory of each project in the stored order, with no way to change it', async () => {
    fetchProjects.mockResolvedValue([{ ...shop, notes: ["L'API tourne sur api.test", 'pnpm seulement'] }, libre]);
    render(<SettingsProjects projects={summaries} agents={[]} />);
    await waitFor(() => expect(screen.getByText('shop')).toBeTruthy());
    const [shopRow, libreRow] = screen.getAllByRole('listitem').filter((row) => row.querySelector('dl') !== null) as [HTMLElement, HTMLElement];
    expect(within(shopRow).getAllByRole('listitem').map((note) => note.textContent)).toEqual(["L'API tourne sur api.test", 'pnpm seulement']);
    expect(within(shopRow).queryByText('Aucune note pour ce projet')).toBeNull();
    expect(within(libreRow).getByText('Aucune note pour ce projet')).toBeTruthy();
    expect(within(libreRow).queryByRole('listitem')).toBeNull();
    expect(screen.queryByRole('button')).toBeNull();
    expect(screen.queryByRole('textbox')).toBeNull();
    expect(screen.getByText(/demandez-le à l'orchestrateur\.$/)).toBeTruthy();
  });

  it('says when no project is declared', async () => {
    fetchProjects.mockResolvedValue([]);
    render(<SettingsProjects projects={[]} agents={[]} />);
    await waitFor(() => expect(screen.getByText(/^Aucun projet déclaré/)).toBeTruthy());
    expect(screen.queryByRole('listitem')).toBeNull();
  });

  it('says why nothing is listed when the read fails, and reads again on demand', async () => {
    fetchProjects.mockRejectedValueOnce(new Error('offline'));
    render(<SettingsProjects projects={summaries} agents={[]} />);
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe("La liste des projets n'a pas pu être lue. Le daemon répond-il ?"));
    expect(screen.queryByRole('status')).toBeNull();
    expect(screen.queryByText(/^Aucun projet déclaré/)).toBeNull();

    fetchProjects.mockResolvedValueOnce([shop]);
    fireEvent.click(screen.getByRole('button', { name: 'Réessayer' }));
    await waitFor(() => expect(screen.getByRole('listitem')).toBeTruthy());
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('reads the list again when the projects or the repositories of the agents change, not on any agent update', async () => {
    fetchProjects.mockResolvedValue([shop]);
    const agent = makeAgent();
    const { rerender } = render(<SettingsProjects projects={summaries} agents={[agent]} />);
    await waitFor(() => expect(screen.getByRole('listitem')).toBeTruthy());

    rerender(<SettingsProjects projects={summaries} agents={[{ ...agent, status: 'waiting' }]} />);
    expect(fetchProjects).toHaveBeenCalledTimes(1);
    rerender(<SettingsProjects projects={summaries} agents={[{ ...agent, extraRepos: ['libre'] }]} />);
    expect(fetchProjects).toHaveBeenCalledTimes(2);
    rerender(<SettingsProjects projects={summaries} agents={[]} />);
    expect(fetchProjects).toHaveBeenCalledTimes(3);
    fetchProjects.mockResolvedValue([libre]);
    rerender(<SettingsProjects projects={[...summaries]} agents={[]} />);
    expect(fetchProjects).toHaveBeenCalledTimes(4);
    await waitFor(() => expect(screen.getByRole('listitem').textContent).toMatch(/^libre/));
  });

  it('keeps the last list shown, with its one agent, when a later read fails', async () => {
    fetchProjects.mockResolvedValueOnce([{ ...shop, agentCount: 1 }]);
    const { rerender } = render(<SettingsProjects projects={summaries} agents={[]} />);
    await waitFor(() => expect(screen.getByText('1 agent')).toBeTruthy());
    fetchProjects.mockRejectedValueOnce(new Error('offline'));
    rerender(<SettingsProjects projects={[...summaries]} agents={[]} />);
    await waitFor(() => expect(screen.getByRole('alert')).toBeTruthy());
    expect(screen.getByRole('listitem').textContent).toMatch(/^shop1 agent/);
  });

  it('drops the answer of an earlier read that comes back late', async () => {
    let answerLate: (projects: ProjectView[]) => void = () => {};
    fetchProjects.mockReturnValueOnce(new Promise((resolve) => (answerLate = resolve)));
    fetchProjects.mockResolvedValueOnce([libre]);
    const { rerender } = render(<SettingsProjects projects={summaries} agents={[]} />);
    rerender(<SettingsProjects projects={[]} agents={[]} />);
    await waitFor(() => expect(screen.getByRole('listitem')).toBeTruthy());
    await act(async () => answerLate([shop]));
    expect(screen.getByRole('listitem').textContent).toMatch(/^libre/);
  });
});
