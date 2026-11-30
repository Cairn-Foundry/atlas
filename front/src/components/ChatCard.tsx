// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement, ReactNode } from 'react';
import { cn } from 'cn';
import { useMessages } from '@/hooks/use-messages';
import { CardIcon, type CardIconName } from './CardIcon';

export type CardTone = 'neutral' | 'working' | 'waiting' | 'blocked' | 'success';

const TONE_CLASS: Record<CardTone, string> = {
  neutral: 'text-muted-foreground',
  working: 'text-working',
  waiting: 'text-waiting',
  blocked: 'text-blocked',
  success: 'text-pipeline-success',
};

interface ChatCardProps {
  icon: CardIconName;
  tone: CardTone;
  /** What the card is, in a word or two, next to its icon. */
  state: string;
  ticketRef?: string | null | undefined;
  /** Opens the session of the agent; the whole header is then the button that does. */
  onOpenSession?: (() => void) | undefined;
  /** Names the card as a region of the thread. */
  label?: string | undefined;
  /** The text of the card, the only part of it a drag selects. */
  children?: ReactNode;
  /** Full-width lines under the text, such as the files of a change. */
  rows?: ReactNode;
  footer?: ReactNode;
}

/** The frame every card of the thread shares: state and ticket, then the text, then the actions. */
export function ChatCard({ icon, tone, state, ticketRef, onOpenSession, label, children, rows, footer }: ChatCardProps): ReactElement {
  const messages = useMessages();
  const header = (
    <>
      <CardIcon name={icon} size={14} className={TONE_CLASS[tone]} />
      <span className="min-w-0 flex-none whitespace-nowrap font-semibold">{state}</span>
      {ticketRef != null && <span className="min-w-0 truncate font-mono text-[11px] text-muted-foreground">{ticketRef}</span>}
    </>
  );
  const headerClass = 'flex w-full min-w-0 items-center gap-1.5 px-3 pt-2.5 text-xs leading-4';
  return (
    <section
      aria-label={label}
      className="@container flex w-full min-w-0 flex-col overflow-hidden rounded-[12px] border bg-card text-card-foreground shadow-[0_1px_2px_rgb(16_18_23/0.05)] dark:shadow-none"
    >
      {onOpenSession === undefined ? (
        <p className={cn('m-0', headerClass)}>{header}</p>
      ) : (
        <button
          type="button"
          // The name keeps what the header shows: a label of the action alone would silence the state and the ticket.
          aria-label={[state, ticketRef, messages.actions.openSession].filter(Boolean).join(', ')}
          onClick={onOpenSession}
          className={cn('group/session rounded-t-[11px] text-left focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring', headerClass)}
        >
          {header}
          <span className="ml-auto flex flex-none items-center gap-0.5 text-[11.5px] text-muted-foreground group-hover/session:text-foreground">
            <span className="@max-[260px]:hidden">{messages.chatCard.session}</span>
            <CardIcon name="chevron" size={12} className="transition-transform group-hover/session:translate-x-0.5 motion-reduce:transition-none" />
          </span>
        </button>
      )}
      {children !== undefined && <div className="atlas-card-body flex min-w-0 select-text flex-col gap-0.5 px-3 pb-3 pt-1.5 text-[13px] leading-5">{children}</div>}
      {rows}
      {footer}
    </section>
  );
}

export function CardTitle({ children }: { children: ReactNode }): ReactElement {
  return <p className="m-0 text-[13.5px] font-semibold leading-[19px] [overflow-wrap:anywhere]">{children}</p>;
}

export function CardText({ children }: { children: ReactNode }): ReactElement {
  return <p className="m-0 whitespace-pre-line text-subtle [overflow-wrap:anywhere]">{children}</p>;
}

/** The strip closing a card, where its actions sit; gone when it holds none. */
export function CardFooter({ children }: { children: ReactNode }): ReactElement {
  return (
    <div className="flex min-h-11 flex-wrap items-center justify-end gap-1 border-t border-line bg-card-foot py-[7px] pl-3 pr-2 empty:hidden">
      {children}
    </div>
  );
}
