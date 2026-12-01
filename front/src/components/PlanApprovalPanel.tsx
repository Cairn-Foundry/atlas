// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useId, useState, type ReactElement } from 'react';
import type { AgentView, PendingPlanView, PlanDecision } from '@/lib/contract';
import { decidePlan, refusalOf } from '@/lib/api-client';
import { formatMessageTime } from '@/lib/time';
import { useMessages } from '@/hooks/use-messages';
import { Button } from '@/components/ui/button';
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
    <div className="flex min-h-0 flex-1 flex-col">
      <article className="atlas-report min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto flex w-full max-w-[720px] flex-col gap-5 px-5 pb-8 pt-6 sm:px-8">
          {plan.fields.map((field) => (
            <section key={field.name} className="flex min-w-0 flex-col gap-1">
              <h2 className="m-0 text-xs font-medium text-muted-foreground first-letter:uppercase">
                {messages.steps.recap.fields[field.name] ?? field.name}
              </h2>
              <MarkdownMessage text={field.text} agents={agents} onOpenAgent={onOpenAgent} />
            </section>
          ))}
        </div>
      </article>
      <div className="flex-none px-5 pb-5 sm:px-8">
        <div className="mx-auto w-full max-w-[720px] rounded-[14px] border bg-card shadow-[0_-16px_32px_var(--background)] focus-within:border-ring/60">
          <label htmlFor={commentId} className="sr-only">
            {messages.plan.commentLabel}
          </label>
          <textarea
            id={commentId}
            value={comment}
            disabled={isBusy}
            placeholder={messages.plan.commentPlaceholder}
            onChange={(event) => setComment(event.target.value)}
            className="block max-h-80 min-h-[120px] w-full resize-none bg-transparent px-4 pb-1.5 pt-3.5 text-sm leading-[22px] outline-none [field-sizing:content] placeholder:text-muted-foreground disabled:opacity-60"
          />
          <div className="flex flex-wrap items-center justify-between gap-x-3 gap-y-2 px-4 pb-3 pt-2">
            <span aria-live="polite" className={status.state === 'failed' ? 'text-xs text-blocked-text' : 'text-xs text-muted-foreground'}>
              {status.state === 'failed'
                ? status.reason
                : messages.plan.submitted(plan.version, formatMessageTime(plan.submittedAt, now, messages))}
            </span>
            <span className="ml-auto flex flex-wrap gap-2">
              <Button
                variant="outline"
                className={BUTTON_CLASS}
                disabled={isBusy || comment.trim() === ''}
                onClick={() => decide({ type: 'request-changes', comment: comment.trim() })}
              >
                {messages.plan.requestChanges}
              </Button>
              <Button className={BUTTON_CLASS} disabled={isBusy} onClick={() => decide({ type: 'approve' })}>
                {messages.plan.approve}
              </Button>
            </span>
          </div>
        </div>
      </div>
    </div>
  );
}
