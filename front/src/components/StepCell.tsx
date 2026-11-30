// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useRef, useState } from 'react';
import type { ReactElement } from 'react';
import { Popover } from 'radix-ui';
import type { AgentStepView, AgentView } from '@/lib/contract';
import { cn } from 'cn';
import { activeMs, formatTokens, passLabel, weightedTokens } from '@/lib/steps';
import { formatDuration } from '@/lib/time';
import { useMessages } from '@/hooks/use-messages';
import { AgentCard } from './AgentCard';
import { StepRecap } from './StepRecap';

interface StepCellProps {
  agent: AgentView;
  step: AgentStepView;
  now: number;
  isDimmed: boolean;
  onOpenAgent: (agentId: string) => void;
}

function FinishedStep({ agent, step, onOpenAgent }: Pick<StepCellProps, 'agent' | 'step' | 'onOpenAgent'>): ReactElement {
  const messages = useMessages();
  const [isRecapOpen, setIsRecapOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const recapRef = useRef<HTMLDivElement>(null);
  // Radix dismisses on a click only if mousedown and mouseup reached the document, and the d3-zoom
  // of the board canvas stops both. The capture phase gets the click whatever the target does.
  useEffect(() => {
    if (!isRecapOpen) {
      return;
    }
    const isInRecapOrBrick = (target: EventTarget | null) =>
      [triggerRef, recapRef].some((ref) => ref.current?.contains(target as Node));
    // A drag that starts inside, like a text selection, may send its click to an ancestor of both ends.
    let isPressInside = false;
    const trackPress = ({ target }: PointerEvent) => {
      isPressInside = isInRecapOrBrick(target);
    };
    const closeOnOutsideClick = ({ target }: MouseEvent) => {
      if (!isPressInside && !isInRecapOrBrick(target)) {
        setIsRecapOpen(false);
      }
      isPressInside = false;
    };
    document.addEventListener('pointerdown', trackPress, true);
    document.addEventListener('click', closeOnOutsideClick, true);
    return () => {
      document.removeEventListener('pointerdown', trackPress, true);
      document.removeEventListener('click', closeOnOutsideClick, true);
    };
  }, [isRecapOpen]);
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
    <Popover.Root open={isRecapOpen} onOpenChange={setIsRecapOpen}>
      <Popover.Trigger asChild>
        <button
          ref={triggerRef}
          type="button"
          aria-label={label}
          className={cn(
            look,
            'nodrag nopan cursor-pointer outline-none transition-[border-color,box-shadow] duration-150 motion-reduce:transition-none hover:border-foreground/25 focus-visible:border-foreground/25 focus-visible:ring-[3px] focus-visible:ring-ring/50 data-[state=open]:border-foreground/25',
          )}
        >
          {content}
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          ref={recapRef}
          side="bottom"
          align="start"
          sideOffset={6}
          collisionPadding={12}
          aria-label={step.name}
          className={cn(
            'z-50 max-h-[var(--radix-popover-content-available-height)] overflow-y-auto rounded-[10px] border bg-popover p-3 text-popover-foreground shadow-[0_1px_2px_rgba(16,18,23,0.06),0_8px_24px_-8px_rgba(16,18,23,0.25)] outline-none animate-in fade-in zoom-in-95 duration-150 motion-reduce:animate-none',
            // Room to read what the step delivered; a step that handed nothing over keeps a narrow recap.
            step.delivered.length > 0 ? 'w-[min(32rem,calc(100vw-24px))]' : 'w-72',
          )}
        >
          <StepRecap agent={agent} step={step} onOpenAgent={onOpenAgent} />
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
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
