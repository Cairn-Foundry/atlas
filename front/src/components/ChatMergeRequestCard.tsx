// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement, ReactNode } from 'react';
import type { AgentView, MessageCard } from '@/lib/contract';
import { mergeRequestLoop } from '@/lib/merge-requests';
import { useBricks } from '@/hooks/use-bricks';
import { useMessages } from '@/hooks/use-messages';
import { MergeRequestLoopLine, MergeRequestSummary } from './MergeRequestSummary';

interface ChatMergeRequestCardProps {
  card: MessageCard;
  /** The agent the card follows; gone once archived, then only the links stay. */
  agent: AgentView | undefined;
  /** The actions of the message, at the bottom of the card. */
  children?: ReactNode;
}

/** The merge requests an agent opened, followed live in the thread: pipeline, threads, loop. */
export function ChatMergeRequestCard({ card, agent, children }: ChatMergeRequestCardProps): ReactElement {
  const messages = useMessages();
  const bricks = useBricks();
  const loop = agent === undefined ? null : mergeRequestLoop(agent, bricks);
  return (
    <section
      aria-label={`${messages.message.cardKind['merge-request']} ${card.ticketRef}`}
      className="flex min-w-0 flex-col rounded-[10px] border bg-card text-card-foreground"
    >
      <p className="m-0 flex items-baseline gap-2 px-3 pt-3 text-xs">
        <span className="font-medium text-subtle">{messages.message.cardKind['merge-request']}</span>
        <span className="font-mono text-muted-foreground">{card.ticketRef}</span>
      </p>
      <ul className="m-0 flex list-none flex-col divide-y divide-line p-0">
        {card.mergeRequests.map((url) => {
          const mergeRequest = agent?.mergeRequests.find((candidate) => candidate.url === url);
          return (
            <li key={url} className="min-w-0 px-3 py-2.5">
              {mergeRequest === undefined ? (
                <a href={url} target="_blank" rel="noreferrer" className="block truncate text-xs text-foreground underline-offset-2 hover:underline">
                  {url}
                </a>
              ) : (
                <MergeRequestSummary mergeRequest={mergeRequest} />
              )}
            </li>
          );
        })}
      </ul>
      {loop !== null && (
        <div className="border-t border-line px-3 py-2">
          <MergeRequestLoopLine loop={loop} />
        </div>
      )}
      {/* Hidden when the message has no action, so no empty strip closes the card. */}
      <div className="border-t border-line px-3 pb-3 pt-2 empty:hidden">{children}</div>
    </section>
  );
}
