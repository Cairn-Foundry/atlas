// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';
import { cn } from 'cn';
import type { AgentView, MergeRequestView, MessageCard, PipelineState } from '@/lib/contract';
import { mergeRequestLoop, mergeRequestReference } from '@/lib/merge-requests';
import { useBricks } from '@/hooks/use-bricks';
import { useMessages } from '@/hooks/use-messages';
import type { Messages } from '@/lib/messages/fr';
import { CardIcon } from './CardIcon';
import { ChatCard } from './ChatCard';
import { MergeRequestLoopLine, PIPELINE_DOT } from './MergeRequestSummary';

/** A running pipeline is amber here: nothing else in the thread tells it apart from one without a result. */
const ROW_DOT: Record<PipelineState, string> = { ...PIPELINE_DOT, ['running']: 'bg-waiting motion-safe:animate-pulse' };

const ROW_CLASS =
  'flex w-full min-w-0 items-center gap-2 px-3 py-2 text-foreground no-underline hover:bg-card-foot focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring';

/** Where a merge request stands, in one line: its repository and number, its pipeline, its threads. */
function describeMergeRequest(mergeRequest: MergeRequestView, messages: Messages): string {
  const text = messages.mergeRequest;
  const { state, pipeline, pendingThreads, answeredThreads, checkedAt, forge } = mergeRequest;
  const answered = answeredThreads > 0 ? text.answered(answeredThreads) : null;
  const threads = pendingThreads > 0 ? [text.pending(pendingThreads), answered].filter(Boolean).join(', ') : (answered ?? text.noThread);
  return [
    mergeRequestReference(mergeRequest),
    state === null || state === 'open' ? null : text.state[state],
    pipeline === null ? null : text.pipeline[pipeline],
    forge === null ? text.notFollowed : checkedAt === null ? text.notRead : threads,
  ]
    .filter(Boolean)
    .join(', ');
}

function MergeRequestRow({ mergeRequest }: { mergeRequest: MergeRequestView }): ReactElement {
  const messages = useMessages();
  const { url, title, pipeline, readError } = mergeRequest;
  return (
    <a href={url} target="_blank" rel="noreferrer" aria-label={messages.mergeRequest.openLabel(mergeRequestReference(mergeRequest))} className={ROW_CLASS}>
      {pipeline !== null && <span aria-hidden="true" className={cn('size-[7px] flex-none rounded-full', ROW_DOT[pipeline])} />}
      <span className="flex min-w-0 flex-1 flex-col">
        {title !== null && (
          <span className="truncate text-[12.5px] font-semibold leading-[19px]" title={title}>
            {title}
          </span>
        )}
        <span className="font-mono text-[11.5px] leading-[18px] text-muted-foreground [overflow-wrap:anywhere]">{describeMergeRequest(mergeRequest, messages)}</span>
        {readError !== null && <span className="text-xs text-blocked-text">{messages.mergeRequest.readError(readError)}</span>}
      </span>
      <CardIcon name="chevron" size={12} className="text-muted-foreground" />
    </a>
  );
}

interface ChatMergeRequestCardProps {
  card: MessageCard;
  /** The agent the card follows; gone once archived, then only the links stay. */
  agent: AgentView | undefined;
  onOpenSession?: (() => void) | undefined;
}

/** The merge requests an agent opened, followed live in the thread: pipeline, threads, loop. */
export function ChatMergeRequestCard({ card, agent, onOpenSession }: ChatMergeRequestCardProps): ReactElement {
  const messages = useMessages();
  const bricks = useBricks();
  const loop = agent === undefined ? null : mergeRequestLoop(agent, bricks);
  return (
    <ChatCard
      icon="mergeRequest"
      tone="neutral"
      state={messages.chatCard.state['merge-request']}
      ticketRef={card.ticketRef}
      onOpenSession={onOpenSession}
      label={`${messages.chatCard.state['merge-request']} ${card.ticketRef ?? ''}`}
      rows={
        <>
          <ul className="m-0 mt-2.5 flex list-none flex-col divide-y divide-line border-t border-line p-0">
            {card.mergeRequests.map((url) => {
              const mergeRequest = agent?.mergeRequests.find((candidate) => candidate.url === url);
              return (
                <li key={url} className="min-w-0">
                  {mergeRequest === undefined ? (
                    <a href={url} target="_blank" rel="noreferrer" className={cn(ROW_CLASS, 'text-xs')}>
                      <span className="min-w-0 truncate">{url}</span>
                    </a>
                  ) : (
                    <MergeRequestRow mergeRequest={mergeRequest} />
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
        </>
      }
    />
  );
}
