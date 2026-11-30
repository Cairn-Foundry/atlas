// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';
import { cn } from 'cn';
import type { CardStep, StepState } from '@/lib/contract';
import { useMessages } from '@/hooks/use-messages';

const SEGMENT_LOOK: Record<StepState, string> = {
  ['upcoming']: 'bg-line',
  ['current']: 'bg-working',
  ['done']: 'bg-slot',
  ['skipped']: 'bg-[repeating-linear-gradient(90deg,var(--slot)_0_3px,transparent_3px_6px)]',
  ['external']: 'bg-slot',
};

/** The workflow of a card as one thin bar, a segment per step, with the current one named under it. */
export function StepProgress({ steps }: { steps: readonly CardStep[] }): ReactElement | null {
  const messages = useMessages();
  if (steps.length === 0) return null;
  const currentIndex = steps.findIndex((step) => step.state === 'current');
  const current = steps[currentIndex];
  return (
    <div className="mt-2 flex flex-col gap-1">
      <ol className="m-0 flex list-none gap-[3px] p-0">
        {steps.map((step, index) => {
          const description = `${step.name} (${messages.steps.state[step.state]})`;
          return (
            <li key={index} title={description} className={cn('h-[3px] min-w-0 flex-1 rounded-sm', SEGMENT_LOOK[step.state])}>
              <span className="sr-only">{description}</span>
            </li>
          );
        })}
      </ol>
      {current !== undefined && (
        <p aria-hidden="true" className="m-0 flex justify-between gap-2 text-[11.5px] leading-4 text-muted-foreground">
          <span className="min-w-0 truncate font-medium text-foreground">{current.name}</span>
          <span className="flex-none">{messages.chatCard.stepOf(currentIndex + 1, steps.length)}</span>
        </p>
      )}
    </div>
  );
}
