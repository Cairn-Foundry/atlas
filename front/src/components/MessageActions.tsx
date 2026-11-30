// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';
import { cn } from 'cn';
import type { MessageAction, MessageKind } from '@/lib/contract';
import { resumeAgent, saveNote } from '@/lib/api-client';
import { useMessages } from '@/hooks/use-messages';
import { Button } from '@/components/ui/button';
import { ApiActionButton } from './ApiActionButton';
import { ArchiveButton } from './ArchiveButton';
import { CardFooter } from './ChatCard';

export const CARD_BUTTON_CLASS = 'h-7 rounded-[7px] px-2.5 text-[12.5px]';

/** The kinds whose card asks for something that is done in the session, and says so on a button. */
type SessionCallKind = Extract<MessageKind, 'question' | 'blocked' | 'plan'>;

function isSessionCallKind(kind: MessageKind): kind is SessionCallKind {
  return kind === 'question' || kind === 'blocked' || kind === 'plan';
}

type FooterAction = Extract<MessageAction, { type: 'link' | 'resume' | 'archive' | 'save-note' }> | { type: 'session' };

interface ActionButtonProps {
  action: FooterAction;
  kind: MessageKind;
  /** The one action of the card that stands out. */
  isMain: boolean;
  agentId: string | null;
  onOpenAgent: (agentId: string) => void;
}

function ActionButton({ action, kind, isMain, agentId, onOpenAgent }: ActionButtonProps): ReactElement | null {
  const messages = useMessages();
  const variant = isMain ? 'default' : 'ghost';
  const className = cn(CARD_BUTTON_CLASS, !isMain && 'text-subtle');
  if (action.type === 'link') {
    return (
      <Button asChild variant={variant} className={className}>
        <a href={action.url} target="_blank" rel="noreferrer">
          {action.label}
        </a>
      </Button>
    );
  }
  if (action.type === 'save-note') {
    return <ApiActionButton label={messages.chatCard.note.keep} variant={variant} className={className} isSingleUse run={() => saveNote(action.repo, action.note)} />;
  }
  if (agentId === null) return null;
  switch (action.type) {
    case 'session':
      return isSessionCallKind(kind) ? (
        <Button variant={variant} className={className} onClick={() => onOpenAgent(agentId)}>
          {messages.chatCard[kind].action}
        </Button>
      ) : null;
    case 'resume':
      return <ApiActionButton label={messages.actions.reopenSession} variant={variant} className={className} run={() => resumeAgent(agentId)} />;
    case 'archive':
      return <ArchiveButton agentId={agentId} variant={variant} className={className} />;
    default: {
      const unknown: never = action;
      throw new Error(`Unknown action: ${JSON.stringify(unknown)}`);
    }
  }
}

interface MessageActionsProps {
  kind: MessageKind;
  actions: readonly MessageAction[];
  /** The agent the session, resume and archive actions act on. */
  agentId: string | null;
  onOpenAgent: (agentId: string) => void;
}

/**
 * The actions at the foot of a card, the one that moves forward last and set apart. Opening the
 * session is the header's, except where the card calls the master into it.
 */
export function MessageActions({ kind, actions, agentId, onOpenAgent }: MessageActionsProps): ReactElement | null {
  const shown = actions
    .filter((action): action is FooterAction => action.type !== 'apply-catalogue-change' && (action.type !== 'session' || isSessionCallKind(kind)))
    .sort((first, second) => Number(first.type !== 'archive') - Number(second.type !== 'archive'));
  if (shown.length === 0) return null;
  return (
    <CardFooter>
      {shown.map((action, index) => (
        <ActionButton
          key={index}
          action={action}
          kind={kind}
          isMain={index === shown.length - 1 && action.type !== 'archive'}
          agentId={agentId}
          onOpenAgent={onOpenAgent}
        />
      ))}
    </CardFooter>
  );
}
