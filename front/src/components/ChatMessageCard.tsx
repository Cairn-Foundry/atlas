// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';
import type { AgentView, ChatMessage, MessageKind, ProjectSummary } from '@/lib/contract';
import { useMessages } from '@/hooks/use-messages';
import type { Messages } from '@/lib/messages/fr';
import { CardText, CardTitle, ChatCard, type CardTone } from './ChatCard';
import type { CardIconName } from './CardIcon';
import { MarkdownMessage } from './MarkdownMessage';
import { MessageActions } from './MessageActions';
import { StepProgress } from './StepProgress';

const LOOK: Record<MessageKind, { icon: CardIconName; tone: CardTone }> = {
  ['text']: { icon: 'note', tone: 'neutral' },
  ['launch']: { icon: 'launch', tone: 'working' },
  ['decision']: { icon: 'decision', tone: 'neutral' },
  ['workflow']: { icon: 'workflow', tone: 'neutral' },
  ['question']: { icon: 'question', tone: 'waiting' },
  ['blocked']: { icon: 'blocked', tone: 'blocked' },
  ['plan']: { icon: 'plan', tone: 'waiting' },
  ['hold']: { icon: 'pause', tone: 'waiting' },
  ['session-failed']: { icon: 'warning', tone: 'blocked' },
  ['repo-undeclared']: { icon: 'repository', tone: 'waiting' },
  ['note']: { icon: 'note', tone: 'working' },
  // Both have a component of their own: this card only shows one stored without what that component needs.
  ['merge-request']: { icon: 'mergeRequest', tone: 'neutral' },
  ['catalogue']: { icon: 'catalogue', tone: 'working' },
  ['delivered']: { icon: 'check', tone: 'success' },
  ['install-failed']: { icon: 'warning', tone: 'blocked' },
  ['orchestrator-error']: { icon: 'warning', tone: 'blocked' },
  ['catalogue-rejected']: { icon: 'warning', tone: 'blocked' },
  ['broadcast']: { icon: 'check', tone: 'neutral' },
};

/** What a card says: its own sentences where it has some, else the text of the message. */
interface CardCopy {
  title?: string | undefined;
  text?: string | undefined;
  /** A command, a path or an error, in the code font. */
  code?: string | undefined;
  /** What the master is asked to keep, set apart from the question. */
  quote?: string | undefined;
  /** True when the message itself, in Markdown, is what the card says. */
  hasMessage?: boolean;
}

type SaveNote = Extract<ChatMessage['actions'][number], { type: 'save-note' }>;

function cardCopy(kind: MessageKind, message: ChatMessage, note: SaveNote | undefined, messages: Messages): CardCopy {
  const labels = messages.chatCard;
  const detail = message.card?.detail ?? undefined;
  switch (kind) {
    case 'question':
      return { title: labels.question.title, text: labels.question.text };
    case 'blocked':
      return { title: labels.blocked.title, text: labels.blocked.text };
    case 'plan':
      return { title: labels.plan.title };
    case 'hold':
      return { title: labels.hold.title, text: detail };
    case 'session-failed':
      return { title: labels.sessionFailed.title, code: detail };
    case 'repo-undeclared':
      return { title: labels.repoUndeclared.title(detail ?? ''), text: labels.repoUndeclared.text };
    case 'note':
      return note === undefined ? { hasMessage: true } : { title: labels.note.title(note.repo), quote: note.note };
    case 'delivered': {
      const count = message.card?.mergeRequests.length ?? 0;
      if (detail === undefined) return { title: count === 0 ? labels.delivered.work : labels.delivered.review(count) };
      return { title: count === 0 ? labels.delivered.workDone : labels.delivered.opened(count), text: labels.delivered.reserve(detail) };
    }
    case 'install-failed':
      return { title: labels.installFailed.title, text: labels.installFailed.text, code: detail };
    default:
      return { hasMessage: true };
  }
}

interface ChatMessageCardProps {
  message: ChatMessage;
  agents: readonly AgentView[];
  projects?: readonly ProjectSummary[] | undefined;
  onOpenAgent: (agentId: string) => void;
}

/** Any message of the orchestrator that calls for a card, apart from merge requests and the catalogue. */
export function ChatMessageCard({ message, agents, projects, onOpenAgent }: ChatMessageCardProps): ReactElement {
  const messages = useMessages();
  const { actions, agentId, card } = message;
  const note = actions.find((action) => action.type === 'save-note');
  // A proposed note stored before notes had a kind of their own still gets their card.
  const kind: MessageKind = note !== undefined ? 'note' : message.kind;
  const { title, text, code, quote, hasMessage } = cardCopy(kind, message, note, messages);
  const isReserved = kind === 'delivered' && card?.detail != null;
  const { icon, tone }: { icon: CardIconName; tone: CardTone } = isReserved ? { icon: 'warning', tone: 'waiting' } : LOOK[kind];
  // A session that could not open has none to show: the card offers to reopen it.
  const onOpenSession = agentId === null || kind === 'session-failed' ? undefined : () => onOpenAgent(agentId);
  return (
    <ChatCard
      icon={icon}
      tone={tone}
      state={isReserved ? messages.chatCard.delivered.reservedState : messages.chatCard.state[kind]}
      ticketRef={card?.ticketRef}
      onOpenSession={onOpenSession}
      footer={<MessageActions kind={kind} actions={actions} agentId={agentId} onOpenAgent={onOpenAgent} />}
    >
      {title !== undefined && <CardTitle>{title}</CardTitle>}
      {text !== undefined && <CardText>{text}</CardText>}
      {code !== undefined && <p className="m-0 font-mono text-[11.5px] leading-[18px] text-muted-foreground [overflow-wrap:anywhere]">{code}</p>}
      {quote !== undefined && <p className="m-0 mt-1 rounded-[8px] bg-secondary px-2.5 py-1.5 text-[12.5px] leading-[19px] [overflow-wrap:anywhere]">{quote}</p>}
      {hasMessage === true && <MarkdownMessage text={message.text} agents={agents} projects={projects} onOpenAgent={onOpenAgent} />}
      <StepProgress steps={card?.steps ?? []} />
    </ChatCard>
  );
}
