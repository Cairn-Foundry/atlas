// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { describe, expect, it } from 'vitest';
import { recallNext, recallPrevious } from './message-history';

const history = ['one', 'two'];

describe('recallPrevious', () => {
  it('goes from the newest to the oldest, then stops', () => {
    const newest = recallPrevious(history, null, 'draft');
    expect(newest?.text).toBe('two');
    const oldest = recallPrevious(history, newest?.browse ?? null, 'two');
    expect(oldest).toEqual({ browse: { index: 0, draft: 'draft', recalled: 'one' }, text: 'one' });
    expect(recallPrevious(history, oldest?.browse ?? null, 'one')).toBeNull();
  });

  it('has nothing to recall from an empty history', () => {
    expect(recallPrevious([], null, 'draft')).toBeNull();
  });

  it('keeps its place when a message arrives while browsing', () => {
    const newest = recallPrevious(history, null, '');
    expect(recallPrevious([...history, 'three'], newest?.browse ?? null, 'two')?.text).toBe('one');
  });
});

describe('recallNext', () => {
  it('goes to the newer message, then restores the draft', () => {
    const newer = recallNext(history, { index: 0, draft: 'draft', recalled: 'one' });
    expect(newer?.text).toBe('two');
    expect(recallNext(history, newer?.browse ?? null)).toEqual({ browse: null, text: 'draft' });
  });

  it('restores an empty draft', () => {
    expect(recallNext(history, { index: 1, draft: '', recalled: 'two' })).toEqual({ browse: null, text: '' });
  });

  it('does nothing while not browsing', () => {
    expect(recallNext(history, null)).toBeNull();
  });

  it('does nothing once the history was emptied under it, in either direction', () => {
    const browse = { index: 1, draft: 'draft', recalled: 'two' };
    expect(recallNext([], browse)).toBeNull();
    expect(recallPrevious([], browse, 'two')).toBeNull();
  });
});
