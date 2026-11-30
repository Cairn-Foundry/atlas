// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { AgentView } from '@/lib/contract';
import { makeAgent } from '@/test/fixtures';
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

  it('shows no plan with a daemon older than the front, which sends none', () => {
    const older = { ...makeAgent({ liveSessionId: null, report: null }), pendingPlan: undefined };
    renderView(older as unknown as AgentView);
    expect(screen.queryByRole('tablist')).toBeNull();
    expect(screen.getByText(/Session fermée/)).toBeDefined();
  });

  it('shows no tabs when the agent wrote no report', () => {
    renderView(makeAgent({ liveSessionId: null, report: null }));
    expect(screen.queryByRole('tablist')).toBeNull();
  });
});
