// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import type { ProjectSummary, Snapshot } from '@/lib/contract';
import type { StreamState } from '@/lib/stream-state';
import { App } from './App';

let stream: StreamState;
vi.mock('@/hooks/use-atlas-stream', () => ({ useAtlasStream: () => stream }));
vi.mock('@/lib/update', async (importOriginal) => ({ ...(await importOriginal<object>()), startUpdateChecks: () => undefined }));

afterEach(cleanup);

const withProjects = (projects: ProjectSummary[]): StreamState => {
  const snapshot: Snapshot = {
    language: 'fr',
    bricks: [],
    projects,
    agents: [],
    messages: [
      { id: 'm1', role: 'user', kind: 'text', text: 'Regarde @shop', card: null, actions: [], agentId: null, createdAt: '2026-11-22T20:00:00.000Z' },
    ],
    orchestratorBusy: false,
    queuedMessageIds: [],
    stoppableRunId: null,
    isKeepingAwake: false,
  };
  return { snapshot, isConnected: true, isOrchestratorBusy: false, queuedMessageIds: [], stoppableRunId: null };
};

describe('App projects', () => {
  it('suggests and shows as chips the projects of the latest snapshot', () => {
    stream = withProjects([]);
    const { rerender } = render(<App />);
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    fireEvent.change(textarea, { target: { value: '@', selectionStart: 1, selectionEnd: 1 } });
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(screen.queryByTitle('Projet shop')).toBeNull();

    stream = withProjects([{ name: 'shop', path: '/repos/shop' }]);
    rerender(<App />);
    expect(screen.getByRole('option').textContent).toBe('shop/repos/shop');
    expect(screen.getByTitle('Projet shop').textContent).toBe('@shop');

    stream = withProjects([]);
    rerender(<App />);
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(screen.queryByTitle('Projet shop')).toBeNull();
  });
});

describe('App queued messages', () => {
  it('marks in the thread the messages the stream lists as queued, until their run starts', () => {
    stream = { ...withProjects([]), isOrchestratorBusy: true, queuedMessageIds: ['m1'] };
    const { rerender } = render(<App />);
    expect(screen.getByText('En attente')).toBeTruthy();

    stream = { ...stream, queuedMessageIds: [] };
    rerender(<App />);
    expect(screen.queryByText('En attente')).toBeNull();
  });
});
