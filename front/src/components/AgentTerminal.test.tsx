// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { cleanup, render } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AgentTerminal } from './AgentTerminal';

/** The textarea of the terminal opened last: like xterm, the double only has one once opened. */
const opened = vi.hoisted(() => ({ textarea: null as HTMLTextAreaElement | null }));

vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    textarea: HTMLTextAreaElement | undefined;
    open(container: HTMLElement): void {
      this.textarea = container.appendChild(document.createElement('textarea'));
      opened.textarea = this.textarea;
    }
    onData(): { dispose: () => void } {
      return { dispose: () => undefined };
    }
    loadAddon(): void {}
    focus(): void {}
    dispose(): void {}
  },
}));
vi.mock('@xterm/addon-fit', () => ({
  FitAddon: class {
    fit(): void {}
  },
}));

beforeEach(() => {
  opened.textarea = null;
  Object.defineProperty(document, 'fonts', { configurable: true, value: { load: () => Promise.resolve([]) } });
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe(): void {}
      disconnect(): void {}
    },
  );
  vi.stubGlobal(
    'WebSocket',
    class {
      addEventListener(): void {}
      close(): void {}
    },
  );
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('AgentTerminal', () => {
  it('keeps the textarea of its terminal empty for as long as it is open', async () => {
    const view = render(<AgentTerminal agentId="agent-1" sessionId="session-1" />);
    const textarea = await vi.waitFor(() => {
      if (opened.textarea === null) throw new Error('terminal not opened');
      return opened.textarea;
    });
    vi.useFakeTimers();
    const type = (value: string): void => {
      textarea.value = value;
      textarea.dispatchEvent(new Event('input'));
      vi.runAllTimers();
    };

    type('peut-');
    expect(textarea.value).toBe('');
    view.unmount();
    type('peut-');
    expect(textarea.value).toBe('peut-');
  });
});
