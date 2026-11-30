// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, describe, expect, it, vi } from 'vitest';
import { ApiError, fetchUsage, stopOrchestratorRun, withdrawMessage } from './api-client';

const daemonFetch = vi.fn<(path: string, init?: RequestInit) => Promise<Response>>();
vi.mock('@/lib/daemon-connection', () => ({
  daemonFetch: (...args: [string, RequestInit?]) => daemonFetch(...args),
}));

afterEach(() => daemonFetch.mockReset());

describe('fetchUsage', () => {
  it('asks the daemon for the period in days, and for none over all time', async () => {
    daemonFetch.mockImplementation(() => Promise.resolve(new Response('{}')));
    await fetchUsage(30);
    expect(daemonFetch).toHaveBeenLastCalledWith('/api/usage?days=30');
    await fetchUsage(null);
    expect(daemonFetch).toHaveBeenLastCalledWith('/api/usage');
  });

  it('fails when the daemon refuses', async () => {
    daemonFetch.mockResolvedValue(new Response('{"error":"period refused"}', { status: 400 }));
    await expect(fetchUsage(8)).rejects.toThrow(ApiError);
  });
});

describe.each([
  { call: stopOrchestratorRun, path: '/api/orchestrator/runs/a%2Fb/stop' },
  { call: withdrawMessage, path: '/api/messages/a%2Fb/withdraw' },
])('POST $path', ({ call, path }) => {
  it('is done on a success, the id kept in its own segment', async () => {
    daemonFetch.mockResolvedValue(new Response(null, { status: 204 }));
    await expect(call('a/b')).resolves.toBeNull();
    expect(daemonFetch).toHaveBeenCalledWith(path, { method: 'POST' });
  });

  it('gives the reason of a refusal that came too late', async () => {
    daemonFetch.mockResolvedValue(Response.json({ error: 'trop tard' }, { status: 409 }));
    await expect(call('a/b')).resolves.toBe('trop tard');
  });

  it.each([409, 500])('fails on a %i that says no reason it can show', async (status) => {
    daemonFetch.mockResolvedValue(new Response(null, { status }));
    await expect(call('a/b')).rejects.toThrow(`${path} answered ${status}`);
  });
});
