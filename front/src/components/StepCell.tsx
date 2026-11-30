// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';
import type { AgentStepView, AgentView } from '@/lib/contract';
import { cn } from 'cn';
import { activeMs, formatTokens, passLabel, weightedTokens } from '@/lib/steps';
import { formatDuration } from '@/lib/time';
import { useMessages } from '@/hooks/use-messages';
import { AgentCard } from './AgentCard';
import { RecapPopover } from './RecapPopover';

interface StepCellProps {
  agent: AgentView;
  step: AgentStepView;
  now: number;
  isDimmed: boolean;
  onOpenAgent: (agentId: string) => void;
}

function FinishedStep({ agent, step, onOpenAgent }: Pick<StepCellProps, 'agent' | 'step' | 'onOpenAgent'>): ReactElement {
  const messages = useMessages();
  const isExternal = step.state === 'external';
  const duration = isExternal ? null : activeMs(step);
  const pass = passLabel(step.pass, messages);
  const label = [
    step.name,
    pass,
    messages.steps.finished,
    duration === null ? null : formatDuration(duration),
    step.usage === null ? null : `${formatTokens(weightedTokens(step.usage), messages)}${messages.steps.tokensSpoken}`,
    messages.steps.recap.open,
  ]
    .filter(Boolean)
    .join(', ');
  const look = 'flex h-[104px] w-full flex-col justify-between rounded-[10px] border bg-background/60 dark:bg-card/60 p-3 text-left text-muted-foreground';
  const content = (
    <>
      <span className="flex min-w-0 items-baseline gap-2">
        <span className="truncate text-[13px] font-medium text-foreground">{step.name}</span>
        {pass !== null && <span className="flex-none text-xs">{pass}</span>}
      </span>
      <span className="flex min-w-0 items-baseline gap-1.5 whitespace-nowrap text-xs">
        {isExternal ? (
          <span>{messages.steps.state.external}</span>
        ) : (
          <>
            <span>{messages.steps.finished}</span>
            {duration !== null && <span>{formatDuration(duration)}</span>}
            {step.usage !== null && (
              <span className="tabular-nums" title={messages.steps.tokensTitle}>
                {formatTokens(weightedTokens(step.usage), messages)}
                <span className="sr-only">{messages.steps.tokensSpoken}</span>
              </span>
            )}
          </>
        )}
      </span>
    </>
  );
  // Atlas measured nothing of a step done outside it: there is no recap to open.
  if (isExternal) {
    return <div className={look}>{content}</div>;
  }
  return (
    <RecapPopover agent={agent} step={step} onOpenAgent={onOpenAgent}>
      <button
        type="button"
        aria-label={label}
        className={cn(
          look,
          'nodrag nopan cursor-pointer outline-none transition-[border-color,box-shadow] duration-150 motion-reduce:transition-none hover:border-foreground/25 focus-visible:border-foreground/25 focus-visible:ring-[3px] focus-visible:ring-ring/50 data-[state=open]:border-foreground/25',
        )}
      >
        {content}
      </button>
    </RecapPopover>
  );
}

function EmptySlot({ step }: { step: AgentStepView }): ReactElement {
  const messages = useMessages();
  const isSkipped = step.state === 'skipped';
  const pass = passLabel(step.pass, messages);
  return (
    <div className="flex h-[104px] items-start gap-2 rounded-[10px] border border-dashed border-slot p-3 text-[13px] text-subtle">
      <span className={cn('truncate', isSkipped && 'line-through')}>{step.name}</span>
      {isSkipped && <span className="sr-only">({messages.steps.state.skipped})</span>}
      {pass !== null && <span className="flex-none text-xs">{pass}</span>}
    </div>
  );
}

export function StepCell({ agent, step, now, isDimmed, onOpenAgent }: StepCellProps): ReactElement {
  switch (step.state) {
    case 'current':
      return <AgentCard agent={agent} now={now} isDimmed={isDimmed} onOpen={onOpenAgent} />;
    case 'done':
    case 'external':
      return <FinishedStep agent={agent} step={step} onOpenAgent={onOpenAgent} />;
    case 'upcoming':
    case 'skipped':
      return <EmptySlot step={step} />;
    default: {
      const unknown: never = step.state;
      throw new Error(`Unknown step state: ${String(unknown)}`);
    }
  }
}
