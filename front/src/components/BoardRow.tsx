// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';
import { cn } from 'cn';
import type { AgentView } from '@/lib/contract';
import { matchesFilter, type FilterKey } from '@/lib/filters';
import { currentStep } from '@/lib/steps';
import { groupWorkflowLoops } from '@/lib/workflow-loops';
import { useBricks } from '@/hooks/use-bricks';
import { AgentCard } from './AgentCard';
import { CanvasPopover } from './CanvasPopover';
import { StepCell } from './StepCell';
import { WorkflowLoop } from './WorkflowLoop';
import { WorkflowSummary } from './WorkflowSummary';

/** A column of the board: as wide as `COLUMN_WIDTH` in lib/canvas on wide screens. */
const CELL_CLASS = 'min-w-0 md:w-[208px] md:flex-none';
/** Lines the cells of a row up with those inside a loop's box, which sit below its border and padding. */
const CELL_IN_LOOP_ROW_CLASS = 'md:mt-[9px]';

interface BoardRowProps {
  agent: AgentView;
  filter: FilterKey;
  now: number;
  onOpenAgent: (agentId: string) => void;
}

/** One agent's workflow: the steps and loops left to right on wide screens, stacked on small ones, then the agent card when it is not on a step. */
export function BoardRow({ agent, filter, now, onOpenAgent }: BoardRowProps): ReactElement {
  const items = groupWorkflowLoops(agent.steps, useBricks());
  const hasLoop = items.some((item) => item.kind === 'loop');
  const cellClass = cn(CELL_CLASS, hasLoop && CELL_IN_LOOP_ROW_CLASS);
  const isDimmed = !matchesFilter(agent, filter);
  // Without a title of its own, the daemon falls back on the reference: saying it twice tells nothing.
  const hasTitle = agent.title !== agent.ticketRef;
  const name = hasTitle ? `${agent.ticketRef}: ${agent.title}` : agent.ticketRef;
  return (
    <section aria-label={`${name}, ${agent.repoName}`} className="flex flex-col gap-2">
      {/* On the board the title takes its own width, past the columns of a short workflow: the node does not clip it. */}
      <h2 className="m-0 flex h-6 min-w-0 items-center gap-2 px-0.5 text-sm font-semibold md:w-max">
        <CanvasPopover
          ariaLabel={name}
          widthClassName="w-[min(22rem,calc(100vw-24px))]"
          trigger={
            <button type="button" className="nodrag nopan flex min-w-0 cursor-pointer items-baseline rounded-[5px] text-left underline-offset-2 hover:underline focus-visible:outline-2 focus-visible:outline-ring">
              <span className="flex-none font-mono text-xs">{agent.ticketRef}</span>
              {hasTitle && <span className="truncate">: {agent.title}</span>}
            </button>
          }
        >
          <WorkflowSummary agent={agent} />
        </CanvasPopover>
        {[agent.repoName, ...agent.extraRepos].map((repoName) => (
          <span key={repoName} className="truncate rounded-[5px] bg-secondary px-1.5 py-px text-[11px] font-normal leading-4 text-subtle">
            {repoName}
          </span>
        ))}
      </h2>
      <div className="flex flex-col gap-2 md:flex-row md:items-start md:gap-6">
        {items.map((item) =>
          item.kind === 'loop' ? (
            <WorkflowLoop key={item.iterations[0].pass.id} agent={agent} loop={item} now={now} isDimmed={isDimmed} onOpenAgent={onOpenAgent} />
          ) : (
            <div key={item.step.id} className={cellClass}>
              <StepCell agent={agent} step={item.step} now={now} isDimmed={isDimmed} onOpenAgent={onOpenAgent} />
            </div>
          ),
        )}
        {/* No current step, so no card in the steps above: the agent closes its row. */}
        {currentStep(agent) === undefined && (
          <div className={cellClass}>
            <AgentCard agent={agent} now={now} isDimmed={isDimmed} onOpen={onOpenAgent} />
          </div>
        )}
      </div>
    </section>
  );
}
