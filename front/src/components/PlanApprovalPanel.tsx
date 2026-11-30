// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useId, useState, type ReactElement } from 'react';
import type { AgentView, PendingPlanView, PlanDecision } from '@/lib/contract';
import { decidePlan, refusalOf } from '@/lib/api-client';
import { formatMessageTime } from '@/lib/time';
import { useMessages } from '@/hooks/use-messages';
import { Button } from '@/components/ui/button';
import { Textarea } from '@/components/ui/textarea';
import { MarkdownMessage } from './MarkdownMessage';

/** `sent`: the daemon took the decision, and the agent has yet to come back without the plan. */
type Status = { state: 'idle' | 'pending' | 'sent' } | { state: 'failed'; reason: string };

const BUTTON_CLASS = 'h-11 rounded-[10px] px-3.5 text-[13px]';

interface PlanApprovalPanelProps {
  agentId: string;
  plan: PendingPlanView;
  agents: readonly AgentView[];
  now: number;
  onOpenAgent: (agentId: string) => void;
}

/**
 * The plan an agent submitted, and the master's decision on it: approve it, or send it back with
 * what to change. No session is needed, and a refusal of the daemon says why in place.
 */
export function PlanApprovalPanel({ agentId, plan, agents, now, onOpenAgent }: PlanApprovalPanelProps): ReactElement {
  const messages = useMessages();
  const commentId = useId();
  const [comment, setComment] = useState('');
  const [status, setStatus] = useState<Status>({ state: 'idle' });
  const isBusy = status.state === 'pending' || status.state === 'sent';

  const decide = (decision: PlanDecision): void => {
    setStatus({ state: 'pending' });
    decidePlan(agentId, { stepId: plan.stepId, version: plan.version, decision }).then(
      () => setStatus({ state: 'sent' }),
      (cause: unknown) => setStatus({ state: 'failed', reason: refusalOf(cause) ?? messages.plan.unreachable }),
    );
  };

  return (
    <article className="atlas-report mx-auto flex w-full max-w-[820px] flex-col gap-5 px-5 pb-12 pt-6 sm:px-8">
      <p className="m-0 text-xs text-muted-foreground">
        {plan.stepName}, {messages.plan.version(plan.version)}, {formatMessageTime(plan.submittedAt, now, messages)}
      </p>
      {plan.fields.map((field) => (
        <section key={field.name} className="flex min-w-0 flex-col gap-1">
          <h2 className="m-0 text-xs font-medium text-muted-foreground first-letter:uppercase">
            {messages.steps.recap.fields[field.name] ?? field.name}
          </h2>
          <MarkdownMessage text={field.text} agents={agents} onOpenAgent={onOpenAgent} />
        </section>
      ))}
      <div className="flex flex-col gap-2 border-t pt-4">
        <label htmlFor={commentId} className="text-xs font-medium text-subtle">
          {messages.plan.commentLabel}
        </label>
        <Textarea id={commentId} value={comment} disabled={isBusy} onChange={(event) => setComment(event.target.value)} />
        <div className="flex flex-wrap items-center gap-2">
          <Button className={BUTTON_CLASS} disabled={isBusy} onClick={() => decide({ type: 'approve' })}>
            {messages.plan.approve}
          </Button>
          <Button
            variant="outline"
            className={BUTTON_CLASS}
            disabled={isBusy || comment.trim() === ''}
            onClick={() => decide({ type: 'request-changes', comment: comment.trim() })}
          >
            {messages.plan.requestChanges}
          </Button>
          <span aria-live="polite" className="text-xs text-blocked-text">
            {status.state === 'failed' ? status.reason : null}
          </span>
        </div>
      </div>
    </article>
  );
}
