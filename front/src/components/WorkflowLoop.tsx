// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useState } from 'react';
import type { CSSProperties, ReactElement } from 'react';
import type { AgentView } from '@/lib/contract';
import { cn } from 'cn';
import { rowWidth } from '@/lib/canvas';
import {
  activeIterationIndex,
  iterationState,
  iterationSteps,
  loopColumnCount,
  passReason,
  type LoopItem,
  type LoopIteration,
  type PassReason,
} from '@/lib/workflow-loops';
import type { Messages } from '@/lib/messages/fr';
import { useMessages } from '@/hooks/use-messages';
import { RecapPopover } from './RecapPopover';
import { StepCell } from './StepCell';
import { StrokeIcon } from './StrokeIcon';

const PIP_CLASS = 'relative inline-flex h-5 min-w-5 flex-none items-center justify-center gap-1 rounded-full border px-1.5 text-[11px] font-medium leading-none';

/** How a pip looks in each state; a held agent turns the one in progress amber. */
const PIP_LOOK = {
  done: 'border-transparent bg-foreground text-background',
  current: 'border-2 border-working font-semibold text-working',
  held: 'border-2 border-waiting font-semibold text-waiting-text',
  upcoming: 'border-dashed border-slot text-muted-foreground',
  skipped: 'border-dashed border-slot text-muted-foreground line-through',
};

/** What a pass reported, in the words of its loop: problems for a review, feedback for a watch. */
function countLabel(count: number, isWatch: boolean, messages: Messages): string {
  return isWatch ? messages.steps.loop.feedbackCount(count) : messages.steps.loop.problems(count);
}

/**
 * Why a pass ran, null when the one before reported nothing to run it for. The causes a watch
 * names speak for themselves on screen; a bare count says it ran the pass again.
 */
function reasonLabels(reason: PassReason, messages: Messages): { shown: string; spoken: string } | null {
  const texts = messages.steps.loop;
  if (reason.kind === 'feedback') {
    const causes = [reason.isPipelineFailed ? texts.pipelineFailed : null, reason.hasThreads ? texts.threadsWaiting : null].filter(Boolean);
    if (causes.length > 0) {
      const named = causes.join(', ');
      return { shown: named, spoken: texts.relaunched(named) };
    }
  }
  if (reason.count === null || reason.count === 0) {
    return null;
  }
  const counted = texts.relaunched(countLabel(reason.count, reason.kind === 'feedback', messages));
  return { shown: counted, spoken: counted };
}

interface WorkflowLoopProps {
  agent: AgentView;
  loop: LoopItem;
  now: number;
  isDimmed: boolean;
  onOpenAgent: (agentId: string) => void;
}

/**
 * A loop of the workflow as one element of its row: the cells of one iteration, then a band with
 * the pass reached, one pip per pass to show another iteration, and why the shown one ran.
 */
export function WorkflowLoop({ agent, loop, now, isDimmed, onOpenAgent }: WorkflowLoopProps): ReactElement {
  const messages = useMessages();
  const texts = messages.steps.loop;
  const { brick, iterations } = loop;
  const activeIndex = activeIterationIndex(iterations);
  const active = iterations[activeIndex] ?? iterations[0];
  const held = agent.status === 'waiting' || agent.status === 'blocked' ? agent.status : null;

  // The master's choice holds until the loop moves on, or the agent stops for him on its card.
  const followKey = `${active.pass.id}:${iterationState(active)}:${held}`;
  const [choice, setChoice] = useState<{ followKey: string; passId: string | null }>({ followKey, passId: null });
  if (choice.followKey !== followKey) {
    setChoice({ followKey, passId: null });
  }
  const shownIndex = iterations.findIndex((iteration) => iteration.pass.id === choice.passId);
  const index = shownIndex >= 0 ? shownIndex : activeIndex;
  const shown = iterations[index] ?? active;

  const previous = iterations[index - 1];
  const hasReason = previous !== undefined && previous.pass.state === 'done' && iterationState(shown) !== 'skipped';
  const cause = hasReason ? passReason(previous, brick) : null;
  const reason = cause === null ? null : reasonLabels(cause, messages);
  const isPipelineReason = cause?.kind === 'feedback' && cause.isPipelineFailed;

  const lastPass = Math.max(...iterations.map((iteration) => iteration.pass.pass));
  const unplanned = Array.from({ length: Math.max(0, (brick.maxPasses ?? 0) - lastPass) }, (_, offset) => lastPass + offset + 1);

  const pip = (iteration: LoopIteration, isShown: boolean): ReactElement => {
    const state = iterationState(iteration);
    const heldState = state === 'current' ? held : null;
    const word = heldState !== null ? texts.held[heldState] : state === 'current' ? messages.steps.state.current : null;
    const { findings } = iteration.pass;
    const label = [
      messages.steps.pass(iteration.pass.pass),
      word ?? messages.steps.state[state],
      state === 'done' && findings !== null ? countLabel(findings, brick.isWatch, messages) : null,
    ]
      .filter(Boolean)
      .join(', ');
    return (
      <button
        key={iteration.pass.id}
        type="button"
        aria-label={label}
        aria-pressed={isShown}
        aria-current={state === 'current' ? 'step' : undefined}
        data-state-look={heldState !== null ? 'held' : state}
        onClick={() => setChoice({ followKey, passId: iteration.pass.id })}
        className={cn(
          PIP_CLASS,
          PIP_LOOK[heldState !== null ? 'held' : state],
          'nodrag nopan after:absolute after:inset-x-1 after:-bottom-1.5 after:h-0.5 after:rounded-full aria-pressed:after:bg-foreground',
        )}
      >
        {iteration.pass.pass}
        {word !== null && <span>{word}</span>}
      </button>
    );
  };

  const style = { '--loop-width': `${rowWidth(loopColumnCount(brick))}px`, '--loop-columns': loopColumnCount(brick) } as CSSProperties;
  return (
    <div
      role="group"
      aria-label={texts.label(brick.name, active.pass.pass, brick.maxPasses)}
      style={style}
      // Reaches up into the gap under the row's title, so its cells line up with the others.
      className="flex min-w-0 flex-col rounded-[14px] border bg-loop px-2 pt-2 md:-mt-[9px] md:w-(--loop-width) md:flex-none"
    >
      <div className="flex flex-col gap-2 pb-2 md:grid md:auto-cols-[minmax(0,1fr)] md:grid-flow-col md:grid-cols-[repeat(var(--loop-columns),minmax(0,1fr))] md:gap-2.5">
        {iterationSteps(shown).map((step) => (
          <div key={step.id} className="min-w-0">
            <StepCell agent={agent} step={step} now={now} isDimmed={isDimmed} onOpenAgent={onOpenAgent} />
          </div>
        ))}
      </div>
      <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-2 whitespace-nowrap pb-2 text-xs text-muted-foreground md:h-9 md:flex-nowrap md:pb-0">
        {/* The reason gives way first; only a long brick name is cut, past its share of the band. */}
        <span className="flex min-w-0 items-center gap-1.5 text-[13px] font-semibold text-foreground md:max-w-[35%] md:flex-none">
          <StrokeIcon size={16} strokeWidth={1.4} strokeLinecap="round">
            <path d="M13 6.5A5 5 0 0 0 3.6 5M3 9.5A5 5 0 0 0 12.4 11M3.3 2.5V5h2.5M12.7 13.5V11h-2.5" />
          </StrokeIcon>
          <span className="truncate" title={brick.name}>
            {brick.name}
          </span>
        </span>
        <span className="flex-none font-medium tabular-nums text-foreground">{texts.passOf(active.pass.pass, brick.maxPasses)}</span>
        {/* A long budget of passes scrolls rather than leaving the frame; the padding keeps the underline. */}
        <span className="nowheel -my-2 flex min-w-0 max-w-full shrink-0 items-center gap-1 overflow-x-auto py-2 md:max-w-[50%]">
          {iterations.map((iteration) => pip(iteration, iteration === shown))}
          {unplanned.map((pass) => (
            <button
              key={pass}
              type="button"
              disabled
              aria-label={`${messages.steps.pass(pass)}, ${texts.unplanned}`}
              className={cn(PIP_CLASS, 'border-dotted border-slot opacity-55')}
            >
              {pass}
            </button>
          ))}
        </span>
        {reason !== null && previous !== undefined && (
          <RecapPopover key={previous.pass.id} agent={agent} step={previous.pass} onOpenAgent={onOpenAgent}>
            <button
              type="button"
              aria-label={`${reason.spoken}, ${texts.openPreviousRecap(previous.pass.pass)}`}
              title={reason.spoken}
              className="nodrag nopan flex min-w-0 items-center gap-1 rounded-[6px] border bg-card px-1 py-0.5 text-subtle hover:border-foreground/25 data-[state=open]:border-foreground/25 md:ml-auto"
            >
              {isPipelineReason && <span aria-hidden="true" className="size-[7px] flex-none rounded-full bg-blocked" />}
              <span className="truncate">{reason.shown}</span>
            </button>
          </RecapPopover>
        )}
      </div>
    </div>
  );
}
