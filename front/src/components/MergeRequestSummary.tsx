// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';
import type { LoopView } from '@/lib/merge-requests';
import type { MergeRequestView, PipelineState } from '@/lib/contract';
import { cn } from 'cn';
import { mergeRequestNumber, mergeRequestProgress, projectName, mergeRequestReference } from '@/lib/merge-requests';
import { useMessages } from '@/hooks/use-messages';

/** The only colour of a merge request: its pipeline. */
export const PIPELINE_DOT: Record<PipelineState, string> = {
  // Running stays neutral: blue already means an agent at work on the board.
  ['none']: 'border-[1.5px] border-muted-foreground bg-transparent',
  ['running']: 'bg-subtle motion-safe:animate-pulse',
  ['success']: 'bg-pipeline-success',
  ['failed']: 'bg-blocked',
  ['canceled']: 'bg-muted-foreground',
};

export function PipelineDot({ pipeline }: { pipeline: PipelineState }): ReactElement {
  return <span aria-hidden="true" className={cn('size-2 flex-none rounded-full', PIPELINE_DOT[pipeline])} />;
}

/** What the loop is doing: while it watches, the daemon's own words (pipeline running, quiet until...). */
function loopLabel(loop: LoopView, labels: Record<LoopView['phase'], string>): string {
  return loop.phase === 'watching' && loop.reason !== null ? loop.reason : labels[loop.phase];
}

/**
 * The loop of the agent on the feedback of its merge requests, once under all of them: it is
 * the agent's, not one merge request's. In red only when the master is needed.
 */
export function MergeRequestLoopLine({ loop }: { loop: LoopView | null }): ReactElement | null {
  const text = useMessages().mergeRequest;
  if (loop === null) {
    return null;
  }
  const pass = text.pass(loop.pass, loop.maxPasses);
  if (loop.phase === 'held' || loop.phase === 'exhausted') {
    const reason = loop.phase === 'held' ? (loop.reason ?? text.loop.held) : text.loop.exhausted;
    return <p className="m-0 text-xs text-blocked-text">{`${reason} · ${pass}`}</p>;
  }
  return <p className="m-0 text-xs text-muted-foreground">{`${loopLabel(loop, text.loop)} · ${pass}`}</p>;
}

interface MergeRequestSummaryProps {
  mergeRequest: MergeRequestView;
}

/**
 * One merge request in three lines: where it is and its pipeline, its title, then its threads
 * with the link to the forge. A red line only when the forge cannot be read.
 */
export function MergeRequestSummary({ mergeRequest }: MergeRequestSummaryProps): ReactElement {
  const messages = useMessages();
  const text = messages.mergeRequest;
  const number = mergeRequestNumber(mergeRequest);
  const state = mergeRequest.state;
  const progress = mergeRequestProgress(mergeRequest, text);
  const alert = mergeRequest.readError === null ? null : text.readError(mergeRequest.readError);

  return (
    <div className="flex min-w-0 flex-col gap-1">
      <p className="m-0 flex min-w-0 items-center gap-2 text-xs">
        <span className="min-w-0 truncate font-mono text-muted-foreground">
          {projectName(mergeRequest)}
          {number !== null && <span className="text-foreground"> {number}</span>}
        </span>
        {state !== null && state !== 'open' && (
          <span className="flex-none rounded-[5px] bg-secondary px-1.5 py-px text-[11px] leading-4 text-subtle">{text.state[state]}</span>
        )}
        {mergeRequest.pipeline !== null && (
          <span className="ml-auto flex flex-none items-center gap-1.5 text-muted-foreground">
            <PipelineDot pipeline={mergeRequest.pipeline} />
            {text.pipeline[mergeRequest.pipeline]}
          </span>
        )}
      </p>
      {mergeRequest.title !== null && <p className="m-0 truncate text-[13px] leading-[18px]" title={mergeRequest.title}>{mergeRequest.title}</p>}
      <p className="m-0 flex min-w-0 items-baseline gap-3 text-xs text-muted-foreground">
        <span className="min-w-0">{progress}</span>
        <a
          href={mergeRequest.url}
          target="_blank"
          rel="noreferrer"
          aria-label={text.openLabel(mergeRequestReference(mergeRequest))}
          className="ml-auto flex-none font-medium text-foreground underline-offset-2 hover:underline focus-visible:underline"
        >
          {text.open}
        </a>
      </p>
      {alert !== null && <p className="m-0 text-xs text-blocked-text">{alert}</p>}
    </div>
  );
}
