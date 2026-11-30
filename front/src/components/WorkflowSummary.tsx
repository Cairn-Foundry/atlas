// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useState, type ReactElement } from 'react';
import type { AgentView } from '@/lib/contract';
import { formatDuration } from '@/lib/time';
import { formatCount } from '@/lib/usage';
import { useMessages } from '@/hooks/use-messages';
import { Button } from '@/components/ui/button';
import { ArchiveButton } from './ArchiveButton';
import { MergeRequestSummary } from './MergeRequestSummary';
import { RecapRow } from './RecapRow';

const ACTION_CLASS = 'h-7 text-xs';

/** Archives from the summary: in one click once the agent is done, else after saying what it ends. */
function WorkflowArchive({ agent }: { agent: AgentView }): ReactElement {
  const messages = useMessages();
  const text = messages.workflowSummary;
  const [isConfirming, setIsConfirming] = useState(false);
  const [wasCancelled, setWasCancelled] = useState(false);

  if (agent.status === 'done') {
    return <ArchiveButton agentId={agent.id} variant="outline" className={ACTION_CLASS} />;
  }
  if (!isConfirming) {
    return (
      // The button that had the focus left with the confirmation: it comes back here.
      <Button variant="outline" className={ACTION_CLASS} autoFocus={wasCancelled} onClick={() => setIsConfirming(true)}>
        {messages.actions.archive}
      </Button>
    );
  }
  return (
    <div role="group" aria-label={text.confirmLabel} className="flex flex-col gap-2">
      <p className="m-0">{text.confirmArchive}</p>
      <div className="flex justify-end gap-2">
        <Button
          variant="ghost"
          className={ACTION_CLASS}
          autoFocus
          onClick={() => {
            setIsConfirming(false);
            setWasCancelled(true);
          }}
        >
          {text.cancel}
        </Button>
        <ArchiveButton agentId={agent.id} variant="default" className={ACTION_CLASS} />
      </div>
    </div>
  );
}

/** A whole workflow at a glance: its time, tokens, progress and merge requests, and its archiving. */
export function WorkflowSummary({ agent }: { agent: AgentView }): ReactElement {
  const messages = useMessages();
  const text = messages.workflowSummary;
  const recap = messages.steps.recap;
  const { summary } = agent;
  const count = (value: number) => formatCount(value, messages.locale);
  const duration = (value: number | null) => (value === null ? recap.notMeasured : formatDuration(value));
  const total = summary.activeMs === null || summary.waitMs === null ? null : summary.activeMs + summary.waitMs;
  const { tokens } = summary;
  return (
    <div className="flex flex-col gap-3 text-xs">
      <dl className="m-0 flex flex-col gap-1">
        <RecapRow term={recap.activeTime} value={duration(summary.activeMs)} />
        <RecapRow term={text.waitTime} value={duration(summary.waitMs)} />
        <RecapRow term={text.totalTime} value={duration(total)} />
        <RecapRow term={text.stepsDone} value={`${count(summary.doneStepCount)} / ${count(summary.stepCount)}`} />
        <RecapRow term={text.loopPasses} value={count(summary.loopPassCount)} />
        <RecapRow term={recap.toolCalls} value={summary.toolCalls === null ? recap.notMeasured : count(summary.toolCalls)} />
      </dl>
      <dl className="m-0 flex flex-col gap-1 border-t pt-3">
        {tokens === null ? (
          <RecapRow term={recap.tokens} value={recap.notMeasured} />
        ) : (
          <>
            <RecapRow term={recap.input} value={count(tokens.inputTokens)} />
            <RecapRow term={recap.output} value={count(tokens.outputTokens)} />
            <RecapRow term={recap.cacheRead} value={count(tokens.cacheReadTokens)} />
            <RecapRow term={recap.cacheWrite} value={count(tokens.cacheWriteTokens)} />
          </>
        )}
      </dl>
      <p className="m-0 text-muted-foreground">{text.closedStepsOnly}</p>
      <section aria-label={messages.mergeRequest.listLabel} className="flex flex-col gap-3 border-t pt-3">
        {agent.mergeRequests.length === 0 ? (
          <p className="m-0 text-muted-foreground">{text.noMergeRequest}</p>
        ) : (
          agent.mergeRequests.map((mergeRequest) => <MergeRequestSummary key={mergeRequest.url} mergeRequest={mergeRequest} />)
        )}
      </section>
      <div className="flex flex-col items-stretch border-t pt-3">
        <WorkflowArchive agent={agent} />
      </div>
    </div>
  );
}
