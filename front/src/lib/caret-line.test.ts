// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { describe, expect, it } from 'vitest';
import { isCaretOnFirstLine, isCaretOnLastLine } from './caret-line';

function textareaAt(value: string, caret: number): HTMLTextAreaElement {
  const textarea = document.createElement('textarea');
  textarea.value = value;
  textarea.setSelectionRange(caret, caret);
  return textarea;
}

describe('caret line without layout', () => {
  it.each([
    ['first', 2, true, false],
    ['middle', 5, false, false],
    ['last', 9, false, true],
  ])('follows the line breaks on the %s line', (_line, caret, isFirst, isLast) => {
    const textarea = textareaAt('one\ntwo\nsix', caret);
    expect(isCaretOnFirstLine(textarea)).toBe(isFirst);
    expect(isCaretOnLastLine(textarea)).toBe(isLast);
  });

  it('is on both ends of a single line, and leaves nothing in the page', () => {
    const textarea = textareaAt('one', 1);
    expect(isCaretOnFirstLine(textarea)).toBe(true);
    expect(isCaretOnLastLine(textarea)).toBe(true);
    expect(document.body.childElementCount).toBe(0);
  });
});
