// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

/** The styles that decide where a text wraps. */
const WRAPPING_STYLES = [
  'font-family',
  'font-size',
  'font-style',
  'font-weight',
  'font-variant',
  'letter-spacing',
  'word-spacing',
  'text-indent',
  'text-transform',
  'line-height',
  'padding-left',
  'padding-right',
  'tab-size',
  'overflow-wrap',
  'word-break',
];

/**
 * Whether soft wrapping leaves the caret on the visual line of each end of the text. A textarea does
 * not tell where it wraps, so a copy of it is laid out with markers. Without layout, every marker
 * sits at 0 and both answers are true.
 */
function measureCaretLine(textarea: HTMLTextAreaElement): { isFirst: boolean; isLast: boolean } {
  const style = window.getComputedStyle(textarea);
  const mirror = document.createElement('div');
  for (const property of WRAPPING_STYLES) mirror.style.setProperty(property, style.getPropertyValue(property));
  Object.assign(mirror.style, {
    position: 'absolute',
    top: '0',
    left: '0',
    visibility: 'hidden',
    whiteSpace: 'pre-wrap',
    boxSizing: 'border-box',
    // The inner width: a scrollbar that takes room narrows the lines.
    width: `${textarea.clientWidth}px`,
  });
  const start = document.createElement('span');
  const caret = document.createElement('span');
  const end = document.createElement('span');
  const { value, selectionStart } = textarea;
  // The caret marker holds what follows it: left empty, it would stay at the end of the line above
  // when the caret opens a wrapped line.
  caret.textContent = value.slice(selectionStart);
  mirror.append(start, value.slice(0, selectionStart), caret, end);
  document.body.append(mirror);
  const result = { isFirst: caret.offsetTop === start.offsetTop, isLast: caret.offsetTop === end.offsetTop };
  mirror.remove();
  return result;
}

export function isCaretOnFirstLine(textarea: HTMLTextAreaElement): boolean {
  return !textarea.value.slice(0, textarea.selectionStart).includes('\n') && measureCaretLine(textarea).isFirst;
}

export function isCaretOnLastLine(textarea: HTMLTextAreaElement): boolean {
  return !textarea.value.slice(textarea.selectionStart).includes('\n') && measureCaretLine(textarea).isLast;
}
