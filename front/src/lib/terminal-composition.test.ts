// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { keepHelperTextareaEmpty } from './terminal-composition';

describe('keepHelperTextareaEmpty', () => {
  let textarea: HTMLTextAreaElement;
  let stop: () => void;

  beforeEach(() => {
    vi.useFakeTimers();
    textarea = document.createElement('textarea');
    stop = keepHelperTextareaEmpty(textarea);
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  function type(value: string, event: string): void {
    textarea.value = value;
    textarea.dispatchEvent(new Event(event));
  }

  it('empties what a keystroke left behind, one task later so xterm reads it first', () => {
    type('peut-', 'input');
    expect(textarea.value).toBe('peut-');
    vi.runAllTimers();
    expect(textarea.value).toBe('');
  });

  it('empties what a composition left behind, one task after its end', () => {
    type('', 'compositionstart');
    type('ê', 'compositionend');
    expect(textarea.value).toBe('ê');
    vi.runAllTimers();
    expect(textarea.value).toBe('');
  });

  it('leaves the value alone while a composition is running', () => {
    type('', 'compositionstart');
    type('^', 'input');
    vi.runAllTimers();
    expect(textarea.value).toBe('^');
  });

  it('keeps a composition that starts before the pending clear runs', () => {
    type('a', 'input');
    type('a', 'compositionstart');
    vi.runAllTimers();
    expect(textarea.value).toBe('a');
  });

  it('no longer empties anything once stopped', () => {
    stop();
    type('a', 'input');
    type('ab', 'compositionend');
    vi.runAllTimers();
    expect(textarea.value).toBe('ab');
  });
});
