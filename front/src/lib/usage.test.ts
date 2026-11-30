// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { describe, expect, it } from 'vitest';
import { barPercent, formatUsageDay, totalTokens } from './usage';

describe('totalTokens', () => {
  it('adds the four kinds at face value', () => {
    expect(totalTokens({ inputTokens: 1, outputTokens: 20, cacheReadTokens: 300, cacheWriteTokens: 4000 })).toBe(4321);
  });
});

describe('barPercent', () => {
  it('shows a share of the largest bar, never hiding what is not zero', () => {
    expect(barPercent(50, 200)).toBe(25);
    expect(barPercent(1, 1_000_000)).toBe(1);
    expect(barPercent(0, 200)).toBe(0);
    expect(barPercent(0, 0)).toBe(0);
  });
});

describe('formatUsageDay', () => {
  it('keeps the day of the report in every time zone, and the key of an unreadable one', () => {
    expect(formatUsageDay('2026-11-03', 'en-US')).toBe('Nov 3, 2026');
    expect(formatUsageDay('someday', 'en-US')).toBe('someday');
  });
});
