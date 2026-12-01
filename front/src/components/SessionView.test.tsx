// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { AgentView } from '@/lib/contract';
import { makeAgent, makeMergeRequest, makeStep } from '@/test/fixtures';
import { SessionView } from './SessionView';

afterEach(cleanup);

const report = { stepName: 'Rapport', markdown: '### Conclusion\n\nAucun finding bloquant.', writtenAt: '2026-11-22T21:00:00.000Z' };

function renderView(agent: AgentView) {
  return render(<SessionView agent={agent} agents={[agent]} now={Date.parse('2026-11-22T21:05:00.000Z')} onBack={() => {}} onOpenAgent={() => {}} />);
}

describe('SessionView', () => {
  it('opens on the report once the session is closed', () => {
    renderView(makeAgent({ liveSessionId: null, report }));
    expect(screen.getByRole('tab', { name: 'Rapport' }).getAttribute('aria-selected')).toBe('true');
    expect(screen.getByRole('heading', { name: 'Conclusion' })).toBeDefined();
  });

  it('switches to the terminal and back', () => {
    renderView(makeAgent({ liveSessionId: null, report }));
    fireEvent.click(screen.getByRole('tab', { name: 'Terminal' }));
    expect(screen.queryByRole('heading', { name: 'Conclusion' })).toBeNull();
    expect(screen.getByText(/Session fermée/)).toBeDefined();
    fireEvent.click(screen.getByRole('tab', { name: 'Rapport' }));
    expect(screen.getByRole('heading', { name: 'Conclusion' })).toBeDefined();
  });

  it('sends a single resume while the first one runs, then allows another', async () => {
    let answer: (response: { ok: boolean; status: number }) => void = () => undefined;
    const fetchMock = vi.fn(() => new Promise((resolve) => (answer = resolve)));
    vi.stubGlobal('fetch', fetchMock);
    renderView(makeAgent({ liveSessionId: null, report: null }));
    const resume = screen.getByRole('button', { name: 'Relancer' }) as HTMLButtonElement;
    fireEvent.click(resume);
    fireEvent.click(resume);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(resume.disabled).toBe(true);
    answer({ ok: true, status: 204 });
    await waitFor(() => expect(resume.disabled).toBe(false));
    expect(screen.queryByRole('alert')).toBeNull();
    vi.unstubAllGlobals();
  });

  const pendingPlan = {
    stepId: 'step-plan',
    stepName: 'Plan',
    version: 1,
    submittedAt: '2026-11-22T21:00:00.000Z',
    fields: [{ name: 'plan', text: '### Approche\n\nUn seul commit.' }],
  };

  it('opens on the plan that waits for a decision, even while the session is open', () => {
    renderView(makeAgent({ pendingPlan, report }));
    expect(screen.getByRole('tab', { name: 'Plan' }).getAttribute('aria-selected')).toBe('true');
    expect(screen.getByRole('heading', { name: 'Approche' })).toBeDefined();
    expect(screen.getByRole('tab', { name: 'Rapport' })).toBeDefined();
  });

  it('offers the decision on a plan once the session is closed', () => {
    renderView(makeAgent({ liveSessionId: null, report: null, pendingPlan }));
    expect((screen.getByRole('button', { name: 'Approuver' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('replaces the plan with its new version and forgets the comment on the one before', () => {
    const view = (agent: AgentView) => <SessionView agent={agent} agents={[agent]} now={Date.parse('2026-11-22T21:05:00.000Z')} onBack={() => {}} onOpenAgent={() => {}} />;
    const { rerender } = render(view(makeAgent({ pendingPlan })));
    fireEvent.change(screen.getByLabelText('Changements à apporter'), { target: { value: 'Deux commits.' } });
    rerender(view(makeAgent({ pendingPlan: null })));
    expect(screen.queryByRole('tab', { name: 'Plan' })).toBeNull();
    rerender(view(makeAgent({ pendingPlan: { ...pendingPlan, version: 2, fields: [{ name: 'plan', text: '### Deux commits' }] } })));
    expect(screen.getByRole('heading', { name: 'Deux commits' })).toBeDefined();
    expect(screen.queryByRole('heading', { name: 'Approche' })).toBeNull();
    expect((screen.getByLabelText('Changements à apporter') as HTMLTextAreaElement).value).toBe('');
  });

  it('shows no plan with a daemon older than the front, which sends none', () => {
    const older = { ...makeAgent({ liveSessionId: null, report: null }), pendingPlan: undefined };
    renderView(older as unknown as AgentView);
    expect(screen.queryByRole('tablist')).toBeNull();
    expect(screen.getByText(/Session fermée/)).toBeDefined();
  });

  it('offers to force the next step on the feedback step only', () => {
    renderView(makeAgent({ stepId: 'ship' }));
    expect(screen.queryByRole('button', { name: "Forcer l'étape suivante" })).toBeNull();
    cleanup();
    renderView(makeAgent({ stepId: 'address-threads' }));
    expect(screen.getByRole('button', { name: "Forcer l'étape suivante" })).toBeDefined();
  });

  it('forces the next step, disabled while the call runs, and shows the refusal of the daemon', async () => {
    let answer: (response: unknown) => void = () => undefined;
    const fetchMock = vi.fn((_url: string) => new Promise((resolve) => (answer = resolve)));
    vi.stubGlobal('fetch', fetchMock);
    renderView(makeAgent({ id: 'a1', stepId: 'address-threads' }));
    const skip = screen.getByRole('button', { name: "Forcer l'étape suivante" }) as HTMLButtonElement;
    fireEvent.click(skip);
    fireEvent.click(skip);
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock.mock.calls[0]?.[0]).toContain('/api/agents/a1/skip-step');
    expect(skip.disabled).toBe(true);
    answer({ ok: false, status: 409, json: () => Promise.resolve({ error: 'le travail est déjà livré' }) });
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('le travail est déjà livré'));
    expect(skip.disabled).toBe(false);
    vi.unstubAllGlobals();
  });

  it('shows no tabs when the agent wrote no report', () => {
    renderView(makeAgent({ liveSessionId: null, report: null }));
    expect(screen.queryByRole('tablist')).toBeNull();
  });

  it('shows the running brick in evidence, and nothing when no step runs', () => {
    const { unmount } = renderView(makeAgent({ steps: [makeStep({ name: 'Implementation' })] }));
    expect(screen.getByText('Implementation').className).toContain('font-semibold');
    unmount();
    renderView(makeAgent({ steps: [makeStep({ name: 'Implementation', state: 'done' })] }));
    expect(screen.queryByText('Implementation')).toBeNull();
  });

  it('shows the projects and the branch as tags', () => {
    renderView(makeAgent({ repoName: 'atlas', extraRepos: ['docs', 'site'], branch: 'fix/ATLAS-47/x' }));
    const tags = screen.getByRole('list', { name: 'Projets et branche' });
    expect(Array.from(tags.querySelectorAll('li')).map((tag) => tag.textContent)).toEqual(['atlas', 'docs', 'site', 'fix/ATLAS-47/x']);
    expect(screen.getByText('fix/ATLAS-47/x').className).toContain('font-mono');
    expect(screen.getByText('atlas').className).not.toContain('font-mono');
  });

  it('shows only the main project and the branch when there is no extra project', () => {
    renderView(makeAgent({ repoName: 'atlas', extraRepos: [], branch: 'main' }));
    expect(screen.getAllByRole('listitem')).toHaveLength(2);
  });

  it('shows no branch tag while the agent has no branch yet', () => {
    renderView(makeAgent({ repoName: 'atlas', extraRepos: [], branch: '' }));
    const tags = screen.getByRole('list', { name: 'Projets et branche' });
    expect(Array.from(tags.querySelectorAll('li')).map((tag) => tag.textContent)).toEqual(['atlas']);
  });

  it('keeps resume as the primary action of a closed session and close apart', () => {
    renderView(makeAgent({ liveSessionId: null, report: null, status: 'done' }));
    const resume = screen.getByRole('button', { name: 'Relancer' }) as HTMLButtonElement;
    const close = screen.getByRole('button', { name: 'Fermer' }) as HTMLButtonElement;
    const archive = screen.getByRole('button', { name: 'Archiver' });
    expect(resume.disabled).toBe(false);
    expect(close.disabled).toBe(true);
    expect(close.parentElement).toBe(archive.parentElement);
    expect(close.parentElement?.contains(resume)).toBe(false);
  });

  it('titles the merge requests section, and omits it without any', () => {
    const { unmount } = renderView(makeAgent({ mergeRequests: [makeMergeRequest()] }));
    expect(screen.getByRole('heading', { name: 'Merge requests liées' })).toBeDefined();
    unmount();
    renderView(makeAgent({ mergeRequests: [] }));
    expect(screen.queryByRole('heading', { name: 'Merge requests liées' })).toBeNull();
  });
});
