// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent, type ReactElement } from 'react';
import { cn } from 'cn';
import type { AgentView, ChatMessage, ProjectSummary } from '@/lib/contract';
import { resetOrchestrator, withdrawMessage } from '@/lib/api-client';
import {
  MAX_ORCHESTRATOR_WIDTH,
  MIN_ORCHESTRATOR_WIDTH,
  clampOrchestratorWidth,
  readOrchestratorWidth,
  storeOrchestratorWidth,
} from '@/lib/orchestrator-width';
import { useMessages } from '@/hooks/use-messages';
import { ChatMessageItem } from './ChatMessageItem';
import { Composer } from './Composer';
import { OrchestratorCore } from './OrchestratorCore';
import { StrokeIcon } from './StrokeIcon';
import { ThinkingIndicator } from './ThinkingIndicator';

interface OrchestratorPanelProps {
  messages: readonly ChatMessage[];
  agents: readonly AgentView[];
  projects: readonly ProjectSummary[];
  isBusy: boolean;
  queuedMessageIds: readonly string[];
  stoppableRunId: string | null;
  now: number;
  onOpenAgent: (agentId: string) => void;
}

// `select-none` is not enough for WebKit: a drag started outside a text still selects every text it crosses.
// The start of the selection is prevented, not the press: a prevented press also stops the overlay scrollbar of
// macOS from dragging, and nothing in the layout tells where that one is.
function keepDragFromSelecting(event: Event): void {
  const target = event.target as Node;
  const element = target instanceof Element ? target : target.parentElement;
  if (element?.closest('.select-text') == null) event.preventDefault();
}

export function OrchestratorPanel({ messages, agents, projects, isBusy, queuedMessageIds, stoppableRunId, now, onOpenAgent }: OrchestratorPanelProps): ReactElement {
  const text = useMessages();
  const threadRef = useRef<HTMLDivElement>(null);
  /** Why the last action on the conversation did not happen. */
  const [notice, setNotice] = useState<string | null>(null);
  const [recalled, setRecalled] = useState<{ text: string }>();
  const asideRef = useRef<HTMLElement>(null);
  /** Null while the layout's default width holds, which grows with the window. */
  const [width, setWidth] = useState<number | null>(readOrchestratorWidth);

  const sentTexts = useMemo(
    () => messages.filter((message) => message.role === 'user').map((message) => message.text),
    [messages],
  );

  // The thread is `relative` so that visually hidden text (sr-only is absolutely positioned) scrolls
  // with it: anchored to the page instead, it stretched the document below the viewport.
  // Scroll the thread only. scrollIntoView would also scroll every ancestor, the window included:
  // in the stacked layout each new message dragged the page down and pushed the board off screen.
  useEffect(() => {
    const thread = threadRef.current;
    if (thread) thread.scrollTop = thread.scrollHeight;
  }, [messages.length, isBusy]);

  // Listened to by hand: React has no `onSelectStart`.
  useEffect(() => {
    const thread = threadRef.current;
    thread?.addEventListener('selectstart', keepDragFromSelecting);
    return () => thread?.removeEventListener('selectstart', keepDragFromSelecting);
  }, []);

  const startNewConversation = async (): Promise<void> => {
    setNotice(null);
    try {
      setNotice(await resetOrchestrator());
    } catch {
      setNotice(text.orchestrator.newConversationFailed);
    }
  };

  const withdraw = async (message: ChatMessage): Promise<void> => {
    setNotice(null);
    try {
      const refusal = await withdrawMessage(message.id);
      if (refusal === null) setRecalled({ text: message.text });
      else setNotice(refusal);
    } catch {
      setNotice(text.orchestrator.withdrawFailed);
    }
  };

  const startResize = (event: PointerEvent<HTMLDivElement>): void => {
    const aside = asideRef.current;
    if (event.button !== 0 || aside === null) return;
    // Without it the drag selects the text of the board and the thread.
    event.preventDefault();
    const handle = event.currentTarget;
    handle.setPointerCapture(event.pointerId);
    const startX = event.clientX;
    const startWidth = aside.getBoundingClientRect().width;
    // Stays null on a plain click, so the two clicks of a reset never pin the default width.
    let draggedWidth: number | null = null;
    const follow = (move: globalThis.PointerEvent): void => {
      // The panel sits on the right: dragging its left border leftwards widens it.
      draggedWidth = clampOrchestratorWidth(startWidth + startX - move.clientX, window.innerWidth);
      setWidth(draggedWidth);
    };
    const finish = (): void => {
      handle.removeEventListener('pointermove', follow);
      handle.removeEventListener('pointerup', finish);
      handle.removeEventListener('pointercancel', finish);
      if (draggedWidth !== null) storeOrchestratorWidth(draggedWidth);
    };
    handle.addEventListener('pointermove', follow);
    handle.addEventListener('pointerup', finish);
    handle.addEventListener('pointercancel', finish);
  };

  const nudgeWidth = (event: KeyboardEvent<HTMLDivElement>): void => {
    const step = event.key === 'ArrowLeft' ? 16 : event.key === 'ArrowRight' ? -16 : 0;
    const aside = asideRef.current;
    if (step === 0 || aside === null) return;
    event.preventDefault();
    const next = clampOrchestratorWidth(aside.getBoundingClientRect().width + step, window.innerWidth);
    setWidth(next);
    storeOrchestratorWidth(next);
  };

  const resetWidth = (): void => {
    setWidth(null);
    storeOrchestratorWidth(null);
  };

  return (
    <aside
      ref={asideRef}
      aria-label={text.orchestrator.title}
      style={width === null ? undefined : ({ '--orchestrator-width': `${width}px` } as CSSProperties)}
      className={cn(
        'relative flex h-[560px] w-full flex-none flex-col border-t border-border bg-background lg:h-auto lg:border-l lg:border-t-0',
        // The max width mirrors MIN_BOARD_WIDTH: a window made narrower after the drag still leaves the board its share.
        width === null ? 'lg:w-[320px] xl:w-[360px] 2xl:w-[400px]' : 'lg:w-(--orchestrator-width) lg:max-w-[calc(100vw-480px)]',
      )}
    >
      {/* Only beside the board: stacked below it, the panel takes the full width. */}
      <div
        role="separator"
        tabIndex={0}
        aria-orientation="vertical"
        aria-label={text.orchestrator.resize}
        aria-valuemin={MIN_ORCHESTRATOR_WIDTH}
        aria-valuemax={MAX_ORCHESTRATOR_WIDTH}
        aria-valuenow={width ?? undefined}
        title={text.orchestrator.resizeHint}
        onPointerDown={startResize}
        onKeyDown={nudgeWidth}
        onDoubleClick={resetWidth}
        className="absolute inset-y-0 -left-1 z-10 hidden w-2 cursor-col-resize touch-none outline-none before:absolute before:inset-y-0 before:left-1/2 before:w-px before:-translate-x-1/2 before:transition-colors hover:before:bg-foreground/25 focus-visible:before:w-0.5 focus-visible:before:bg-ring lg:block"
      />
      <div className="flex h-14 flex-none items-center gap-2.5 border-b border-border bg-background pl-5 pr-3">
        <OrchestratorCore isBusy={isBusy} />
        <span className="text-[15px] font-semibold">{text.orchestrator.title}</span>
        <button
          type="button"
          aria-label={text.orchestrator.newConversation}
          title={text.orchestrator.newConversation}
          disabled={isBusy}
          onClick={() => void startNewConversation()}
          className="ml-auto flex size-9 items-center justify-center rounded-lg text-subtle transition-colors hover:bg-secondary hover:text-foreground disabled:cursor-default disabled:opacity-40 disabled:hover:bg-transparent"
        >
          <StrokeIcon size={16} strokeWidth={1.4} strokeLinecap="round">
            <path d="M8.5 2.5H4A1.5 1.5 0 0 0 2.5 4v8A1.5 1.5 0 0 0 4 13.5h8a1.5 1.5 0 0 0 1.5-1.5V7.5" />
            <path d="M11.5 2.5l2 2-5 5H6.5v-2z" />
          </StrokeIcon>
        </button>
      </div>
      {notice && (
        <p role="status" className="m-0 border-b border-line px-5 py-2 text-xs text-muted-foreground">
          {notice}
        </p>
      )}
      {/* Only the text of a message is selectable: a drag started between or beside them would take the whole thread. */}
      <div
        ref={threadRef}
        className="relative flex min-h-0 flex-1 select-none flex-col gap-6 overflow-y-auto px-5 py-6"
        aria-live="polite"
      >
        {messages.length === 0 && !isBusy && (
          <p className="m-0 text-sm text-muted-foreground">{text.orchestrator.emptyThread}</p>
        )}
        {messages.map((message) => (
          <ChatMessageItem
            key={message.id}
            message={message}
            isQueued={queuedMessageIds.includes(message.id)}
            onWithdraw={(withdrawn) => void withdraw(withdrawn)}
            now={now}
            agents={agents}
            projects={projects}
            onOpenAgent={onOpenAgent}
          />
        ))}
        {isBusy && <ThinkingIndicator />}
      </div>
      <Composer agents={agents} projects={projects} sentTexts={sentTexts} stoppableRunId={stoppableRunId} recalled={recalled} />
    </aside>
  );
}
