// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, describe, expect, it, vi } from 'vitest';
import { ApiError, fetchUsage } from './api-client';

const daemonFetch = vi.fn<(path: string) => Promise<Response>>();
vi.mock('@/lib/daemon-connection', () => ({ daemonFetch: (path: string) => daemonFetch(path) }));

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
