// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

/**
 * Empties xterm's hidden input textarea whenever it is not composing; returns what stops it.
 *
 * xterm only clears it on blur, Enter and Ctrl+C, so a focused terminal holds the whole line typed
 * so far, and the dead-key fallback of its `CompositionHelper` sends that entire value rather than
 * the difference. The clear is deferred by a task: xterm reads the textarea from its own
 * `setTimeout`, set by listeners registered before these, so that read comes first.
 */
export function keepHelperTextareaEmpty(textarea: HTMLTextAreaElement): () => void {
  const listeners = new AbortController();
  const options = { signal: listeners.signal };
  let isComposing = false;
  const clearLater = (): void => {
    setTimeout(() => {
      if (!isComposing) textarea.value = '';
    }, 0);
  };
  textarea.addEventListener(
    'compositionstart',
    () => {
      isComposing = true;
    },
    options,
  );
  textarea.addEventListener(
    'compositionend',
    () => {
      isComposing = false;
      clearLater();
    },
    options,
  );
  textarea.addEventListener(
    'input',
    () => {
      if (!isComposing) clearLater();
    },
    options,
  );
  return () => listeners.abort();
}
