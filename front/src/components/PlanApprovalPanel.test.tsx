// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { PendingPlanView } from '@/lib/contract';
import { makeAgent } from '@/test/fixtures';
import { PlanApprovalPanel } from './PlanApprovalPanel';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const plan: PendingPlanView = {
  stepId: 'step-plan',
  stepName: 'Plan',
  version: 2,
  submittedAt: '2026-11-22T21:00:00.000Z',
  fields: [
    { name: 'plan', text: '### Approche\n\n- Un seul **commit**' },
    { name: 'tests', text: 'Un test par critère.' },
  ],
};

function renderPanel() {
  const agent = makeAgent({ pendingPlan: plan });
  return render(<PlanApprovalPanel agentId={agent.id} plan={plan} agents={[agent]} now={Date.parse('2026-11-22T21:05:00.000Z')} onOpenAgent={() => {}} />);
}

const button = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement;

describe('PlanApprovalPanel', () => {
  it('renders every field of the plan as Markdown, with both decisions', () => {
    renderPanel();
    expect(screen.getByRole('heading', { name: 'Approche' })).toBeDefined();
    expect(screen.getByText('commit').tagName).toBe('STRONG');
    expect(screen.getByText('Un test par critère.')).toBeDefined();
    expect(screen.getByText(/version 2/)).toBeDefined();
    expect(button('Approuver').disabled).toBe(false);
    expect(button('Demander des changements')).toBeDefined();
  });

  it('sends the approval of the version shown, once', async () => {
    const fetchMock = vi.fn((_url: string, _init?: RequestInit) => Promise.resolve({ ok: true, status: 204 }));
    vi.stubGlobal('fetch', fetchMock);
    renderPanel();
    fireEvent.click(button('Approuver'));
    fireEvent.click(button('Approuver'));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    const [url, init] = fetchMock.mock.calls[0]!;
    expect(url).toContain('/api/agents/');
    expect(url).toContain('/plan-decision');
    expect(JSON.parse(init!.body as string)).toEqual({ stepId: 'step-plan', version: 2, decision: { type: 'approve' } });
    expect(button('Approuver').disabled).toBe(true);
  });

  it('asks for changes only with a comment, and sends it', async () => {
    const fetchMock = vi.fn((_url: string, _init?: RequestInit) => Promise.resolve({ ok: true, status: 204 }));
    vi.stubGlobal('fetch', fetchMock);
    renderPanel();
    const comment = screen.getByLabelText('Changements à apporter');
    expect(button('Demander des changements').disabled).toBe(true);
    fireEvent.change(comment, { target: { value: '   ' } });
    expect(button('Demander des changements').disabled).toBe(true);
    fireEvent.change(comment, { target: { value: ' Ajoute un test. ' } });
    fireEvent.click(button('Demander des changements'));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    expect(JSON.parse(fetchMock.mock.calls[0]![1]!.body as string).decision).toEqual({ type: 'request-changes', comment: 'Ajoute un test.' });
  });

  it('says in place that Atlas is unreachable when no answer comes', async () => {
    vi.stubGlobal('fetch', vi.fn(() => Promise.reject(new TypeError('network'))));
    renderPanel();
    fireEvent.click(button('Approuver'));
    await waitFor(() => expect(screen.getByText('Atlas est injoignable, réessayez.')).toBeDefined());
    expect(button('Approuver').disabled).toBe(false);
  });

  it('says in place why the daemon refused, and lets the master decide again', async () => {
    const refusal = "aucun plan de ATLAS-1 n'attend de décision";
    vi.stubGlobal('fetch', vi.fn(() => Promise.resolve({ ok: false, status: 422, json: () => Promise.resolve({ error: refusal }) })));
    renderPanel();
    fireEvent.click(button('Approuver'));
    await waitFor(() => expect(screen.getByText(refusal)).toBeDefined());
    expect(button('Approuver').disabled).toBe(false);
  });
});
