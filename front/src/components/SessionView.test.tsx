// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { AgentView } from '@/lib/contract';
import { makeAgent, makeMergeRequest, makeStep } from '@/test/fixtures';
import { SessionView } from './SessionView';

afterEach(() => {
  cleanup();
  window.localStorage.clear();
});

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
    expect(screen.getByRole('tab', { name: 'Plan à valider' }).getAttribute('aria-selected')).toBe('true');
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
    expect(screen.queryByRole('tab', { name: 'Plan à valider' })).toBeNull();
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

  it('sets the running step apart in the timeline, and marks none when no step runs', () => {
    const { unmount } = renderView(makeAgent({ steps: [makeStep({ name: 'Implementation' })] }));
    expect(screen.getByText('Implementation').closest('[aria-current="step"]')).not.toBeNull();
    unmount();
    renderView(makeAgent({ steps: [makeStep({ name: 'Implementation', state: 'done' })] }));
    expect(document.querySelector('[aria-current="step"]')).toBeNull();
  });

  it('opens the recap of a closed step from the timeline, in a tab that closes', () => {
    const steps = [makeStep({ id: 's1', name: 'Plan', state: 'done', delivered: [{ name: 'plan', text: '### Un seul commit' }] }), makeStep({ id: 's2', name: 'Implementation' })];
    renderView(makeAgent({ steps }));
    fireEvent.click(screen.getByRole('button', { name: 'Voir le récapitulatif de Plan' }));
    expect(screen.getByRole('tab', { name: 'Plan' }).getAttribute('aria-selected')).toBe('true');
    expect(screen.getByRole('heading', { name: 'Un seul commit' })).toBeDefined();
    fireEvent.click(screen.getByRole('button', { name: 'Fermer le récapitulatif' }));
    expect(screen.queryByRole('tab', { name: 'Plan' })).toBeNull();
  });

  it('folds the steps done before the current one once there are enough of them', () => {
    const steps = ['A', 'B', 'C'].map((name, index) => makeStep({ id: `d${index}`, name, state: 'done' }));
    renderView(makeAgent({ steps: [...steps, makeStep({ id: 'now', name: 'Current' })] }));
    expect(screen.queryByText('A')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: /3 étapes terminées/ }));
    expect(screen.getByText('A')).toBeDefined();
  });

  it('lists every project and the branch in the code section', () => {
    renderView(makeAgent({ repoName: 'atlas', extraRepos: ['docs', 'site'], branch: 'fix/ATLAS-47/x' }));
    const projects = screen.getByRole('list', { name: 'Projets' });
    expect(Array.from(projects.querySelectorAll('li')).map((project) => project.textContent)).toEqual(['atlas', 'docs', 'site']);
    expect(screen.getByText('fix/ATLAS-47/x').className).toContain('font-mono');
    expect(screen.getByRole('button', { name: 'Copier la branche' })).toBeDefined();
  });

  it('says the branch is not created while the agent has none', () => {
    renderView(makeAgent({ branch: '' }));
    expect(screen.getByText('pas encore créée')).toBeDefined();
    expect(screen.queryByRole('button', { name: 'Copier la branche' })).toBeNull();
  });

  it('offers resume on a closed session, close on a live one, and archive once done', () => {
    const { unmount } = renderView(makeAgent({ liveSessionId: null, report: null, status: 'done' }));
    expect((screen.getByRole('button', { name: 'Relancer' }) as HTMLButtonElement).disabled).toBe(false);
    expect(screen.getByRole('button', { name: 'Archiver' })).toBeDefined();
    expect(screen.queryByRole('button', { name: 'Fermer la session' })).toBeNull();
    unmount();
    renderView(makeAgent());
    expect(screen.getByRole('button', { name: 'Fermer la session' })).toBeDefined();
    expect(screen.queryByRole('button', { name: 'Relancer' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Archiver' })).toBeNull();
  });

  it('folds a section and remembers it for the next session', () => {
    const { unmount } = renderView(makeAgent());
    fireEvent.click(screen.getByRole('button', { name: /Code/ }));
    expect(screen.getByRole('button', { name: /Code/ }).getAttribute('aria-expanded')).toBe('false');
    unmount();
    renderView(makeAgent({ id: 'agent-2' }));
    expect(screen.getByRole('button', { name: /Code/ }).getAttribute('aria-expanded')).toBe('false');
  });

  it('lists the merge requests with a failed pipeline first, and reopens their section on a failure', () => {
    window.localStorage.setItem('atlas-session-merge-requests-open', 'false');
    const green = makeMergeRequest({ url: 'https://forge/a', number: 1, pipeline: 'success' });
    const red = makeMergeRequest({ url: 'https://forge/b', number: 2, pipeline: 'failed' });
    renderView(makeAgent({ mergeRequests: [green, red] }));
    const section = screen.getByRole('region', { name: 'Merge requests' });
    expect(section.querySelector('button')?.getAttribute('aria-expanded')).toBe('true');
    expect(Array.from(section.querySelectorAll('a')).map((link) => link.getAttribute('href'))).toEqual(['https://forge/b', 'https://forge/a']);
  });

  it('says when there is no merge request yet', () => {
    renderView(makeAgent({ mergeRequests: [] }));
    expect(screen.getByText('Aucune pour le moment.')).toBeDefined();
  });
});
