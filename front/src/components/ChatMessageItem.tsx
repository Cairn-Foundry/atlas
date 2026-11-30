// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useState, type ReactElement } from 'react';
import type { AgentView, ChatMessage, ProjectSummary } from '@/lib/contract';
import { cn } from 'cn';
import { writeClipboardText } from '@/lib/clipboard';
import { formatMessageTime } from '@/lib/time';
import { useMessages } from '@/hooks/use-messages';
import { CatalogueChangeCard } from './CatalogueChangeCard';
import { ChatMergeRequestCard } from './ChatMergeRequestCard';
import { ChatMessageCard } from './ChatMessageCard';
import { MarkdownMessage } from './MarkdownMessage';
import { MessageText } from './MessageText';

interface ChatMessageItemProps {
  message: ChatMessage;
  /** True for a message of the master whose run has not started. */
  isQueued?: boolean | undefined;
  /** Takes the queued message back. */
  onWithdraw?: ((message: ChatMessage) => void) | undefined;
  now: number;
  agents: readonly AgentView[];
  projects?: readonly ProjectSummary[] | undefined;
  onOpenAgent: (agentId: string) => void;
}

function MessageTime({ iso, now }: { iso: string; now: number }): ReactElement {
  const messages = useMessages();
  return (
    <time dateTime={iso} className="text-xs text-muted-foreground">
      {formatMessageTime(iso, now, messages)}
    </time>
  );
}

const COPIED_NOTICE_MS = 1500;

/** Copies `text` to the clipboard; shown when the message is hovered or the button focused. */
function CopyButton({ text }: { text: string }): ReactElement {
  const messages = useMessages();
  const [isCopied, setIsCopied] = useState(false);
  useEffect(() => {
    if (!isCopied) return;
    const timer = setTimeout(() => setIsCopied(false), COPIED_NOTICE_MS);
    return () => clearTimeout(timer);
  }, [isCopied]);

  const copy = (): void => {
    writeClipboardText(text).then(
      () => setIsCopied(true),
      () => setIsCopied(false),
    );
  };

  return (
    <button
      type="button"
      onClick={copy}
      className="rounded-[5px] px-1 text-xs text-muted-foreground opacity-0 transition-opacity hover:text-foreground focus-visible:opacity-100 group-hover:opacity-100 group-focus-within:opacity-100 [@media(hover:none)]:opacity-100"
    >
      <span aria-live="polite">{isCopied ? messages.message.copied : messages.message.copy}</span>
    </button>
  );
}

/** True for what the orchestrator only says: no card, nothing to do. */
function isPlainText(message: ChatMessage): boolean {
  return message.kind === 'text' && message.actions.length === 0;
}

type MessageBodyProps = Omit<ChatMessageItemProps, 'now' | 'isQueued' | 'onWithdraw'>;

function MessageBody({ message, agents, projects, onOpenAgent }: MessageBodyProps): ReactElement {
  const { actions, agentId, card, kind } = message;
  if (isPlainText(message)) return <MarkdownMessage text={message.text} agents={agents} projects={projects} onOpenAgent={onOpenAgent} />;
  // By its action rather than its kind, so a change proposed before the kind existed gets the same card.
  const proposal = actions.find((action) => action.type === 'apply-catalogue-change');
  if (proposal !== undefined) {
    return <CatalogueChangeCard messageId={message.id} change={proposal.change} decision={proposal.decision} reason={card?.detail ?? message.text} />;
  }
  if (kind === 'merge-request' && card !== null) {
    const openSession = agentId === null ? undefined : () => onOpenAgent(agentId);
    return <ChatMergeRequestCard card={card} agent={agents.find((agent) => agent.id === agentId)} onOpenSession={openSession} />;
  }
  return <ChatMessageCard message={message} agents={agents} projects={projects} onOpenAgent={onOpenAgent} />;
}

export function ChatMessageItem({ message, isQueued = false, onWithdraw, now, agents, projects, onOpenAgent }: ChatMessageItemProps): ReactElement {
  const messages = useMessages();
  if (message.role === 'user') {
    return (
      <div className="group flex min-w-0 max-w-[85%] select-none flex-col items-end gap-1 self-end animate-in fade-in slide-in-from-bottom-1 duration-300 motion-reduce:animate-none">
        <div
          className={cn(
            'max-w-full select-text whitespace-pre-wrap [overflow-wrap:anywhere] rounded-[18px] bg-secondary px-3.5 py-2.5 text-sm leading-[21px]',
            isQueued && 'opacity-60',
          )}
        >
          <MessageText text={message.text} agents={agents} projects={projects} onOpenAgent={onOpenAgent} />
        </div>
        <span className="flex items-center gap-1.5 pr-1">
          <CopyButton text={message.text} />
          {isQueued && <span className="text-xs text-muted-foreground">{messages.message.queued}</span>}
          {isQueued && onWithdraw !== undefined && (
            <button
              type="button"
              onClick={() => onWithdraw(message)}
              className="rounded-[5px] px-1 text-xs text-muted-foreground underline underline-offset-2 hover:text-foreground"
            >
              {messages.message.withdraw}
            </button>
          )}
          <MessageTime iso={message.createdAt} now={now} />
        </span>
      </div>
    );
  }
  return (
    <div className={cn('group flex min-w-0 max-w-full select-none flex-col gap-1 text-sm leading-[22px] animate-in fade-in slide-in-from-bottom-1 duration-300 motion-reduce:animate-none', isPlainText(message) ? 'self-start' : 'self-stretch')}>
      <MessageBody message={message} agents={agents} projects={projects} onOpenAgent={onOpenAgent} />
      <span className="flex items-center gap-1.5">
        <MessageTime iso={message.createdAt} now={now} />
        <CopyButton text={message.text} />
      </span>
    </div>
  );
}
