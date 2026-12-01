// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';
import type { AgentView } from '@/lib/contract';
import { mergeRequestLoop } from '@/lib/merge-requests';
import { useBricks } from '@/hooks/use-bricks';
import { useMessages } from '@/hooks/use-messages';
import { MergeRequestLoopLine, MergeRequestSummary } from './MergeRequestSummary';

/** The merge requests of the agent in its session view, one card each, side by side. */
export function MergeRequestStrip({ agent }: { agent: AgentView }): ReactElement | null {
  const messages = useMessages();
  const bricks = useBricks();
  if (agent.mergeRequests.length === 0) {
    return null;
  }
  const loop = mergeRequestLoop(agent, bricks);
  return (
    <section aria-label={messages.mergeRequest.listLabel} className="flex max-h-[40dvh] flex-none flex-col gap-2 overflow-y-auto border-b border-line bg-background px-4 py-3 sm:px-6">
      <h2 className="m-0 text-sm font-semibold">{messages.mergeRequest.title}</h2>
      <ul className="m-0 grid list-none grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-2 p-0">
        {agent.mergeRequests.map((mergeRequest) => (
          <li key={mergeRequest.url} className="min-w-0 rounded-[10px] border bg-card p-3 text-card-foreground">
            <MergeRequestSummary mergeRequest={mergeRequest} />
          </li>
        ))}
      </ul>
      <MergeRequestLoopLine loop={loop} />
    </section>
  );
}
