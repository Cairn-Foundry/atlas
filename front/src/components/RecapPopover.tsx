// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';
import type { AgentStepView, AgentView } from '@/lib/contract';
import { CanvasPopover } from './CanvasPopover';
import { StepRecap } from './StepRecap';

interface RecapPopoverProps {
  agent: AgentView;
  step: AgentStepView;
  onOpenAgent: (agentId: string) => void;
  /** The button that opens the recap; on the board canvas it needs `nodrag nopan`. */
  children: ReactElement;
}

/** The recap of a step, opened by the button it wraps. */
export function RecapPopover({ agent, step, onOpenAgent, children }: RecapPopoverProps): ReactElement {
  return (
    <CanvasPopover
      trigger={children}
      ariaLabel={step.name}
      // Room to read what the step delivered; a step that handed nothing over keeps a narrow recap.
      widthClassName={step.delivered.length > 0 ? 'w-[min(32rem,calc(100vw-24px))]' : 'w-72'}
    >
      <StepRecap agent={agent} step={step} onOpenAgent={onOpenAgent} />
    </CanvasPopover>
  );
}
