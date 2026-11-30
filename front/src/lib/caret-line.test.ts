// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, describe, expect, it } from 'vitest';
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

describe('caret line with soft wrapping', () => {
  const LINE_LENGTH = 10;

  // A layout that wraps every ten characters. As in a browser, an empty marker stays at the end of
  // the line it follows, while one that holds text starts where that text does.
  function wrapEveryTenCharacters(): void {
    Object.defineProperty(HTMLElement.prototype, 'offsetTop', {
      configurable: true,
      get(this: HTMLElement) {
        let before = 0;
        for (let node = this.previousSibling; node !== null; node = node.previousSibling) before += node.textContent?.length ?? 0;
        const lastCharacter = this.textContent === '' ? before - 1 : before;
        return Math.floor(Math.max(lastCharacter, 0) / LINE_LENGTH);
      },
    });
  }

  afterEach(() => {
    Reflect.deleteProperty(HTMLElement.prototype, 'offsetTop');
  });

  it.each([
    ['inside the first line', 5, true, false],
    ['opening the second line', 10, false, false],
    ['inside the second line', 15, false, false],
    ['opening the last line', 20, false, true],
    ['at the end', 25, false, true],
  ])('follows the visual lines with the caret %s', (_position, caret, isFirst, isLast) => {
    wrapEveryTenCharacters();
    const textarea = textareaAt('a'.repeat(25), caret);
    expect(isCaretOnFirstLine(textarea)).toBe(isFirst);
    expect(isCaretOnLastLine(textarea)).toBe(isLast);
  });
});
