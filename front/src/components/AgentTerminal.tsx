// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useRef, type ReactElement } from 'react';
import { FitAddon } from '@xterm/addon-fit';
import { Terminal, type ITheme } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { TERMINAL_SCROLLBACK_LINES, type TerminalClientEvent } from '@/lib/contract';
import { registerTextSurface } from '@/lib/context-menu';
import { websocketUrl } from '@/lib/daemon-connection';
import { messages } from '@/lib/i18n';
import { parseTerminalServerEvent } from '@/lib/socket-events';
import { keepHelperTextareaEmpty } from '@/lib/terminal-composition';
import { subscribeTheme } from '@/lib/theme';
import { useMessages } from '@/hooks/use-messages';

interface AgentTerminalProps {
  agentId: string;
  /** Changes when a new session attaches, so the terminal reconnects to it. */
  sessionId: string;
}

function cssToken(name: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

/** Read from the tokens of the theme shown, so it must be read again when the theme changes. */
function terminalTheme(): ITheme {
  return {
    background: cssToken('--terminal'),
    foreground: cssToken('--terminal-foreground'),
    cursor: cssToken('--terminal-foreground'),
  };
}

const FONT_FAMILY = "'JetBrains Mono Variable', ui-monospace, monospace";
const FONT_SIZE = 13;
const MAX_RETRY_DELAY_MS = 10_000;

/**
 * The terminal reopens on every new session, at any time: taking the focus then would send what the
 * master is typing in the composer to the agent.
 */
function isTypingElsewhere(container: HTMLElement): boolean {
  const active = document.activeElement;
  if (!(active instanceof HTMLElement) || container.contains(active)) return false;
  return active instanceof HTMLInputElement || active instanceof HTMLTextAreaElement || active.isContentEditable;
}

/** Opens a terminal on the agent's session in `container`; returns what closes it. */
function openTerminal(container: HTMLElement, agentId: string): () => void {
  const terminal = new Terminal({
    fontFamily: FONT_FAMILY,
    fontSize: FONT_SIZE,
    lineHeight: 1.35,
    cursorBlink: true,
    scrollback: TERMINAL_SCROLLBACK_LINES,
    theme: terminalTheme(),
  });
  const fit = new FitAddon();
  terminal.loadAddon(fit);
  terminal.open(container);
  // Set by `open`: after it, so that xterm's own listeners come first.
  const stopEmptyingTextarea = terminal.textarea ? keepHelperTextareaEmpty(terminal.textarea) : undefined;
  fit.fit();

  let socket: WebSocket | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | undefined;
  let attempt = 0;
  /** Set once the daemon said the session ended: past that point there is nothing to reconnect to. */
  let hasExited = false;
  /** Set between a lost connection and the next one that opens, so the notice is written once. */
  let isLost = false;
  let isClosed = false;

  const send = (event: TerminalClientEvent): void => {
    if (socket?.readyState === WebSocket.OPEN) {
      socket.send(JSON.stringify(event));
    }
  };
  const sendSize = (): void => send({ type: 'resize', cols: terminal.cols, rows: terminal.rows });
  // Read when written, not at open: the terminal stays connected when the language changes.
  const writeNotice = (text: string): void => terminal.write(`\r\n\x1b[2m${text}\x1b[0m\r\n`);

  const connect = (): void => {
    const current = new WebSocket(websocketUrl(`/ws/terminal/${encodeURIComponent(agentId)}`));
    socket = current;
    current.addEventListener('open', () => {
      if (isLost) {
        // The daemon draws the whole screen again on attach: on top of the old one it would repeat.
        terminal.reset();
        isLost = false;
      }
      // The daemon waits for this first size before it sends the screen, drawn for that size.
      sendSize();
    });
    current.addEventListener('message', (event: MessageEvent<string>) => {
      const payload = parseTerminalServerEvent(event.data);
      if (payload === null) return;
      attempt = 0;
      if (payload.type === 'output') {
        terminal.write(payload.data);
      } else {
        hasExited = true;
        writeNotice(messages().terminal.sessionEnded);
      }
    });
    // A daemon restarting or a dropped connection, while the session still runs: the terminal comes
    // back on its own instead of freezing on the last screen.
    current.addEventListener('close', () => {
      if (isClosed || hasExited || current !== socket) return;
      if (!isLost) {
        isLost = true;
        writeNotice(messages().terminal.connectionLost);
      }
      const delay = Math.min(MAX_RETRY_DELAY_MS, 500 * 2 ** attempt);
      attempt += 1;
      retryTimer = setTimeout(connect, delay);
    });
  };
  connect();

  const input = terminal.onData((data) => send({ type: 'input', data }));
  const observer = new ResizeObserver(() => {
    const { cols, rows } = terminal;
    fit.fit();
    if (terminal.cols !== cols || terminal.rows !== rows) sendSize();
  });
  observer.observe(container);
  // `showTheme` swaps the class the tokens key on before it notifies, so they already hold the new theme.
  const unsubscribeTheme = subscribeTheme(() => {
    terminal.options.theme = terminalTheme();
  });
  // Its text lives in a canvas, out of the DOM selection the context menu reads elsewhere.
  const unregisterSurface = registerTextSurface(container, {
    selectedText: () => terminal.getSelection(),
    paste: (text) => {
      terminal.paste(text);
      terminal.focus();
    },
    selectAll: () => terminal.selectAll(),
  });
  if (!isTypingElsewhere(container)) terminal.focus();

  return () => {
    stopEmptyingTextarea?.();
    unregisterSurface();
    unsubscribeTheme();
    observer.disconnect();
    input.dispose();
    isClosed = true;
    clearTimeout(retryTimer);
    socket?.close();
    terminal.dispose();
  };
}

export function AgentTerminal({ agentId, sessionId }: AgentTerminalProps): ReactElement {
  const label = useMessages().terminal.label;
  const containerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const container = containerRef.current;
    if (container === null) {
      return;
    }
    let isCancelled = false;
    let close: (() => void) | null = null;
    // The terminal measures its cells when it opens: with the web font still loading it would
    // measure the fallback font, and every column would be off once the real one arrives.
    const open = (): void => {
      if (!isCancelled) close = openTerminal(container, agentId);
    };
    document.fonts.load(`${FONT_SIZE}px ${FONT_FAMILY}`).then(open, open);

    return () => {
      isCancelled = true;
      close?.();
    };
  }, [agentId, sessionId]);

  return <div ref={containerRef} role="region" aria-label={label} className="size-full" />;
}
