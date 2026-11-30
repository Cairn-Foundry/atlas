// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useRef, useState } from 'react';
import type { ReactElement } from 'react';
import { Popover } from 'radix-ui';
import type { AgentStepView, AgentView } from '@/lib/contract';
import { cn } from 'cn';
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
  const [isRecapOpen, setIsRecapOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const recapRef = useRef<HTMLDivElement>(null);
  // Radix dismisses on a click only if mousedown and mouseup reached the document, and the d3-zoom
  // of the board canvas stops both. The capture phase gets the click whatever the target does.
  useEffect(() => {
    if (!isRecapOpen) {
      return;
    }
    const isInRecapOrTrigger = (target: EventTarget | null) =>
      [triggerRef, recapRef].some((ref) => ref.current?.contains(target as Node));
    // A drag that starts inside, like a text selection, may send its click to an ancestor of both ends.
    let isPressInside = false;
    const trackPress = ({ target }: PointerEvent) => {
      isPressInside = isInRecapOrTrigger(target);
    };
    const closeOnOutsideClick = ({ target }: MouseEvent) => {
      if (!isPressInside && !isInRecapOrTrigger(target)) {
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
  return (
    <Popover.Root open={isRecapOpen} onOpenChange={setIsRecapOpen}>
      <Popover.Trigger ref={triggerRef} asChild>
        {children}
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
