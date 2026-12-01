// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement, ReactNode } from 'react';
import { Check, ChevronDown, ChevronUp, RotateCw } from 'lucide-react';
import { cn } from 'cn';
import type { AgentStatus, AgentStepView, AgentView, BrickSummary, StepState } from '@/lib/contract';
import { elapsedLabel } from '@/lib/status';
import { activeMs } from '@/lib/steps';
import { formatDuration } from '@/lib/time';
import { formatCount } from '@/lib/usage';
import { activeIterationIndex, groupWorkflowLoops, iterationSteps, type RowItem } from '@/lib/workflow-loops';
import { useMessages } from '@/hooks/use-messages';
import { useStoredFlag } from '@/hooks/use-stored-flag';

/** Below this many steps done, folding them would hide more than it saves. */
const FOLD_THRESHOLD = 3;

/** The current step takes the colour of what the agent is doing on it. */
const CURRENT_TONE: Record<AgentStatus, { node: string; card: string; accent: string }> = {
  ['working']: { node: 'bg-working motion-safe:animate-pulse', card: 'border-working/30 bg-working/10', accent: 'text-working' },
  ['waiting']: { node: 'bg-waiting', card: 'border-waiting-border bg-waiting/10', accent: 'text-waiting-text' },
  ['blocked']: { node: 'bg-blocked', card: 'border-blocked-border bg-blocked/10', accent: 'text-blocked-text' },
  ['done']: { node: 'bg-done', card: 'border-border bg-card', accent: 'text-muted-foreground' },
};

type ItemState = 'done' | 'current' | 'upcoming';

function stepItemState(state: StepState): ItemState {
  if (state === 'current') return 'current';
  return state === 'upcoming' ? 'upcoming' : 'done';
}

function itemState(item: RowItem): ItemState {
  if (item.kind === 'step') return stepItemState(item.step.state);
  const steps = item.iterations.flatMap(iterationSteps);
  if (steps.some((step) => step.state === 'current')) return 'current';
  return steps.some((step) => step.state === 'upcoming') ? 'upcoming' : 'done';
}

function itemKey(item: RowItem): string {
  return item.kind === 'step' ? item.step.id : item.iterations[0].pass.id;
}

function itemActiveMs(item: RowItem): number {
  const steps = item.kind === 'step' ? [item.step] : item.iterations.flatMap(iterationSteps);
  return steps.reduce((total, step) => total + (activeMs(step) ?? 0), 0);
}

function StepNode({ state, status, isSkipped = false }: { state: ItemState; status: AgentStatus; isSkipped?: boolean }): ReactElement {
  if (state === 'current') {
    return (
      <span aria-hidden="true" className={cn('flex size-[18px] flex-none items-center justify-center rounded-full', CURRENT_TONE[status].node)}>
        <span className="size-1.5 rounded-full bg-background" />
      </span>
    );
  }
  if (state === 'done' && !isSkipped) {
    return (
      <span aria-hidden="true" className="flex size-[18px] flex-none items-center justify-center rounded-full border-[1.5px] border-slot bg-muted">
        <Check className="size-2.5 text-subtle" strokeWidth={3.5} />
      </span>
    );
  }
  return <span aria-hidden="true" className={cn('size-[18px] flex-none rounded-full border-[1.5px] border-slot', isSkipped && 'border-dashed')} />;
}

/** One entry of the timeline, with the line down to the next one. */
function TimelineEntry({ children, isLast }: { children: ReactNode; isLast: boolean }): ReactElement {
  return (
    <li
      className={cn(
        'relative pb-3',
        !isLast && 'before:absolute before:bottom-0 before:left-[8.25px] before:top-[22px] before:w-[1.5px] before:bg-line',
      )}
    >
      {children}
    </li>
  );
}

interface StepLineProps {
  step: AgentStepView;
  label: string;
  isSelected: boolean;
  onSelect: (stepId: string) => void;
}

/** A closed step: a button that opens its recap, with what it took on a second line. */
function DoneStepLine({ step, label, isSelected, onSelect }: StepLineProps): ReactElement {
  const messages = useMessages();
  const duration = activeMs(step);
  const isSkipped = step.state === 'skipped';
  const details = [
    step.findings === null ? null : messages.session.findings(step.findings),
    step.model,
    step.toolCalls === null ? null : messages.session.toolCalls(formatCount(step.toolCalls, messages.locale)),
  ].filter((detail) => detail !== null);
  if (isSkipped) {
    return (
      <span className="flex min-h-[22px] flex-1 items-baseline justify-between gap-3 text-[13px] text-muted-foreground">
        <span className="line-through">{label}</span>
        <span className="text-xs">{messages.steps.state.skipped}</span>
      </span>
    );
  }
  return (
    <button
      type="button"
      aria-pressed={isSelected}
      aria-label={messages.session.openStep(label)}
      onClick={() => onSelect(step.id)}
      className={cn(
        '-mx-2 -my-1 flex min-w-0 flex-1 flex-col gap-0.5 rounded-md px-2 py-1 text-left hover:bg-muted/60 focus-visible:outline-2 focus-visible:outline-ring',
        isSelected && 'bg-muted',
      )}
    >
      <span className="flex items-baseline justify-between gap-3 text-[13px]">
        <span className="min-w-0 truncate text-subtle">{label}</span>
        {duration !== null && <span className="flex-none text-xs tabular-nums text-muted-foreground">{formatDuration(duration)}</span>}
      </span>
      {details.length > 0 && <span className="truncate text-xs text-muted-foreground">{details.join(', ')}</span>}
    </button>
  );
}

interface CurrentStepCardProps {
  agent: AgentView;
  step: AgentStepView;
  label: string;
  now: number;
}

/** The step the agent is on, set apart in the colour of its status. */
function CurrentStepCard({ agent, step, label, now }: CurrentStepCardProps): ReactElement {
  const messages = useMessages();
  const tone = CURRENT_TONE[agent.status];
  const elapsed = elapsedLabel(agent, now);
  const model = step.effort === null ? step.model : `${step.model}, ${step.effort}`;
  return (
    <span aria-current="step" className={cn('-my-1 flex min-w-0 flex-1 flex-col gap-1.5 rounded-lg border px-2.5 py-2', tone.card)}>
      <span className="flex items-baseline justify-between gap-3 text-[13px]">
        <span className="min-w-0 truncate font-semibold">{label}</span>
        {elapsed !== null && <span className={cn('flex-none text-xs tabular-nums', tone.accent)}>{elapsed}</span>}
      </span>
      <span className="flex justify-between gap-3 text-xs">
        <span className="text-muted-foreground">{messages.steps.recap.model}</span>
        <span>{model}</span>
      </span>
      {agent.statusReason !== null && agent.status !== 'working' && <span className={cn('text-xs', tone.accent)}>{agent.statusReason}</span>}
    </span>
  );
}

interface SessionTimelineProps {
  agent: AgentView;
  bricks: readonly BrickSummary[];
  now: number;
  selectedStepId: string | null;
  onSelectStep: (stepId: string) => void;
}

/**
 * The workflow of the agent from top to bottom. The steps done before the current one fold into
 * a single line once there are enough of them, and a loop of passes and fixes stays one entry.
 */
export function SessionTimeline({ agent, bricks, now, selectedStepId, onSelectStep }: SessionTimelineProps): ReactElement {
  const messages = useMessages();
  const [isDoneOpen, setIsDoneOpen] = useStoredFlag('atlas-session-done-steps-open', false);
  const items = groupWorkflowLoops(agent.steps, bricks);
  const states = items.map(itemState);
  const currentIndex = states.indexOf('current');
  const doneCount = currentIndex >= FOLD_THRESHOLD && states.slice(0, currentIndex).every((state) => state === 'done') ? currentIndex : 0;
  const isFolded = doneCount > 0 && !isDoneOpen;
  const doneMs = items.slice(0, doneCount).reduce((total, item) => total + itemActiveMs(item), 0);

  /** Inside a loop every pass is numbered, the first one too, so the iterations read apart. */
  const loopStepLabel = (step: AgentStepView): string => `${step.name}, ${messages.steps.pass(step.pass)}`;

  const renderStep = (step: AgentStepView, label: string): ReactElement => {
    const state = stepItemState(step.state);
    if (state === 'current') return <CurrentStepCard agent={agent} step={step} label={label} now={now} />;
    if (state === 'done') return <DoneStepLine step={step} label={label} isSelected={selectedStepId === step.id} onSelect={onSelectStep} />;
    return <span className="min-h-[22px] flex-1 text-[13px] leading-[22px] text-muted-foreground">{label}</span>;
  };

  const renderItem = (item: RowItem, state: ItemState): ReactElement => {
    if (item.kind === 'step') {
      return (
        <div className="flex items-start gap-3">
          <StepNode state={state} status={agent.status} isSkipped={item.step.state === 'skipped'} />
          {renderStep(item.step, item.step.name)}
        </div>
      );
    }
    const active = item.iterations[activeIterationIndex(item.iterations)] ?? item.iterations[0];
    const maxPasses = item.brick.maxPasses;
    const passText =
      state === 'upcoming' ? (maxPasses === null ? null : messages.session.maxPasses(maxPasses)) : messages.session.loopPass(active.pass.pass, maxPasses);
    const steps = item.iterations.flatMap(iterationSteps);
    return (
      <div className="flex items-start gap-3">
        {state === 'current' ? (
          <span aria-hidden="true" className={cn('flex size-[18px] flex-none items-center justify-center rounded-full border-[1.5px] bg-background', CURRENT_TONE[agent.status].accent)}>
            <RotateCw className="size-2.5" strokeWidth={3} />
          </span>
        ) : (
          <StepNode state={state} status={agent.status} />
        )}
        <div className="flex min-w-0 flex-1 flex-col gap-2">
          <span className="flex min-h-[18px] items-baseline justify-between gap-3 text-[13px]">
            <span className={cn('min-w-0 truncate', state === 'current' ? 'font-semibold' : state === 'upcoming' ? 'text-muted-foreground' : 'text-subtle')}>
              {item.brick.name}
            </span>
            {passText !== null && <span className={cn('flex-none text-xs', state === 'current' ? CURRENT_TONE[agent.status].accent : 'text-muted-foreground')}>{passText}</span>}
          </span>
          {state !== 'upcoming' && (
            <ol className="m-0 flex list-none flex-col gap-2 border-l-[1.5px] border-line p-0 pl-3">
              {steps
                .filter((step) => step.state !== 'upcoming')
                .map((step) => (
                  <li key={step.id} className="flex">
                    {renderStep(step, loopStepLabel(step))}
                  </li>
                ))}
            </ol>
          )}
        </div>
      </div>
    );
  };

  return (
    <ol aria-label={messages.session.section.steps} className="m-0 list-none px-5 pb-2 pt-2">
      {doneCount > 0 && (
        <TimelineEntry isLast={false}>
          <button
            type="button"
            aria-expanded={!isFolded}
            title={isFolded ? messages.session.showDoneSteps : undefined}
            onClick={() => setIsDoneOpen(isFolded)}
            className="-mx-2 -my-1 flex w-[calc(100%+1rem)] items-center gap-3 rounded-md px-2 py-1 text-left text-[13px] text-muted-foreground hover:bg-muted/60 hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring"
          >
            <span aria-hidden="true" className="flex size-[18px] flex-none items-center justify-center rounded-full border-[1.5px] border-dashed border-slot">
              {isFolded ? <ChevronDown className="size-2.5" strokeWidth={3} /> : <ChevronUp className="size-2.5" strokeWidth={3} />}
            </span>
            {isFolded ? (
              <span className="flex flex-1 items-baseline justify-between gap-3">
                <span>{messages.session.doneSteps(doneCount)}</span>
                <span className="text-xs tabular-nums">{formatDuration(doneMs)}</span>
              </span>
            ) : (
              messages.session.hideDoneSteps
            )}
          </button>
        </TimelineEntry>
      )}
      {items.map((item, index) =>
        isFolded && index < doneCount ? null : (
          <TimelineEntry key={itemKey(item)} isLast={index === items.length - 1}>
            {renderItem(item, states[index] ?? 'upcoming')}
          </TimelineEntry>
        ),
      )}
    </ol>
  );
}
