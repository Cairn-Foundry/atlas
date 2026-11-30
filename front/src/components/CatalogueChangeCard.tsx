// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useState, type ReactElement } from 'react';
import type { CatalogueChange, CatalogueDecision } from '@/lib/contract';
import { decideCatalogueChange, refusalOf } from '@/lib/api-client';
import { useMessages } from '@/hooks/use-messages';
import type { Messages } from '@/lib/messages/fr';
import { Button } from '@/components/ui/button';
import { CardIcon } from './CardIcon';
import { CardFooter, CardText, CardTitle, ChatCard } from './ChatCard';
import { CARD_BUTTON_CLASS } from './MessageActions';

type Status = { state: 'idle' | 'pending' } | { state: 'failed'; reason: string };

interface CatalogueChangeCardProps {
  messageId: string;
  change: CatalogueChange;
  /** What the master decided, null while the change waits for him. */
  decision: CatalogueDecision | null;
  /** Why the orchestrator proposes it. */
  reason: string;
}

/** What the change touches, as a title: the kind of item and its name. */
function changeTitle(change: CatalogueChange, messages: Messages): string {
  switch (change.type) {
    case 'brick':
      return messages.catalogue.brick(change.id);
    case 'skill':
      return messages.catalogue.skill(change.name);
    case 'subagent':
      return messages.catalogue.subagent(change.name);
    case 'disable':
      return messages.catalogue.disable(change.id);
    case 'enable':
      return messages.catalogue.enable(change.id);
    default: {
      const unknown: never = change;
      throw new Error(`Unknown change: ${JSON.stringify(unknown)}`);
    }
  }
}

/** The files the change writes, by path, so the master reads what he validates. */
function changeFiles(change: CatalogueChange): [string, string][] {
  switch (change.type) {
    case 'brick':
      return [[`bricks/${change.id}.yml`, change.content]];
    case 'skill':
      return Object.entries(change.files).map(([path, content]) => [`skills/${change.name}/${path}`, content ?? '']);
    case 'subagent':
      return [[`subagents/${change.name}.md`, change.content]];
    case 'disable':
    case 'enable':
      return [];
  }
}

function FileView({ path, content }: { path: string; content: string }): ReactElement {
  return (
    <details className="group/file min-w-0 border-t border-line">
      <summary className="flex cursor-pointer list-none items-center gap-2 px-3 py-2 font-mono text-[11.5px] leading-[18px] text-muted-foreground hover:bg-card-foot [&::-webkit-details-marker]:hidden">
        <CardIcon name="chevron" size={12} className="group-open/file:rotate-90" />
        <span className="min-w-0 [overflow-wrap:anywhere]">{path}</span>
      </summary>
      <pre className="m-0 max-h-80 select-text overflow-auto border-t border-line bg-card-foot px-3 py-2 font-mono text-xs leading-[18px] whitespace-pre-wrap [overflow-wrap:anywhere]">
        {content}
      </pre>
    </details>
  );
}

/**
 * A change to the catalogue the orchestrator proposes: what it writes, file by file, and the buttons
 * that apply or refuse it. Nothing is written before the master validates; the daemon keeps his
 * decision on the message, and a refusal of the daemon says why in place.
 */
export function CatalogueChangeCard({ messageId, change, decision, reason }: CatalogueChangeCardProps): ReactElement {
  const messages = useMessages();
  const [status, setStatus] = useState<Status>({ state: 'idle' });
  /** Until the message comes back with it, the decision the daemon just accepted. */
  const [madeHere, setMadeHere] = useState<CatalogueDecision | null>(null);
  const decided = decision ?? madeHere;

  const decide = (wanted: CatalogueDecision): void => {
    setStatus({ state: 'pending' });
    decideCatalogueChange(messageId, wanted).then(
      () => {
        setMadeHere(wanted);
        setStatus({ state: 'idle' });
      },
      (cause: unknown) => setStatus({ state: 'failed', reason: refusalOf(cause) ?? messages.catalogue.unreachable }),
    );
  };

  return (
    <ChatCard
      icon={decided === 'applied' ? 'check' : 'catalogue'}
      tone={decided === null ? 'working' : decided === 'applied' ? 'success' : 'neutral'}
      state={decided === null ? messages.catalogue.label : messages.catalogue.decision[decided]}
      rows={changeFiles(change).map(([path, content]) => (
        <FileView key={path} path={path} content={content} />
      ))}
      footer={
        decided === null ? (
          <CardFooter>
            <span aria-live="polite" className="mr-auto min-w-0 text-[11.5px] leading-4 text-blocked-text">
              {status.state === 'failed' ? status.reason : null}
            </span>
            <Button variant="ghost" className={`${CARD_BUTTON_CLASS} text-subtle`} disabled={status.state === 'pending'} onClick={() => decide('refused')}>
              {messages.catalogue.refuse}
            </Button>
            <Button className={CARD_BUTTON_CLASS} disabled={status.state === 'pending'} onClick={() => decide('applied')}>
              {messages.catalogue.approve}
            </Button>
          </CardFooter>
        ) : null
      }
    >
      <CardTitle>{changeTitle(change, messages)}</CardTitle>
      <CardText>{reason}</CardText>
    </ChatCard>
  );
}
