// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useRef, useState } from 'react';
import type { ReactElement, ReactNode } from 'react';
import { Popover } from 'radix-ui';
import { cn } from 'cn';

interface CanvasPopoverProps {
  /** The button that opens the popover; on the board canvas it needs `nodrag nopan`. */
  trigger: ReactElement;
  ariaLabel: string;
  widthClassName: string;
  children: ReactNode;
}

/** A popover of the board: it closes on an outside click, even on the canvas. */
export function CanvasPopover({ trigger, ariaLabel, widthClassName, children }: CanvasPopoverProps): ReactElement {
  const [isOpen, setIsOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const contentRef = useRef<HTMLDivElement>(null);
  // Radix dismisses on a click only if mousedown and mouseup reached the document, and the d3-zoom
  // of the board canvas stops both. The capture phase gets the click whatever the target does.
  useEffect(() => {
    if (!isOpen) {
      return;
    }
    const isInContentOrTrigger = (target: EventTarget | null) =>
      [triggerRef, contentRef].some((ref) => ref.current?.contains(target as Node));
    // A drag that starts inside, like a text selection, may send its click to an ancestor of both ends.
    let isPressInside = false;
    const trackPress = ({ target }: PointerEvent) => {
      isPressInside = isInContentOrTrigger(target);
    };
    const closeOnOutsideClick = ({ target }: MouseEvent) => {
      if (!isPressInside && !isInContentOrTrigger(target)) {
        setIsOpen(false);
      }
      isPressInside = false;
    };
    document.addEventListener('pointerdown', trackPress, true);
    document.addEventListener('click', closeOnOutsideClick, true);
    return () => {
      document.removeEventListener('pointerdown', trackPress, true);
      document.removeEventListener('click', closeOnOutsideClick, true);
    };
  }, [isOpen]);
  return (
    <Popover.Root open={isOpen} onOpenChange={setIsOpen}>
      <Popover.Trigger ref={triggerRef} asChild>
        {trigger}
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content
          ref={contentRef}
          side="bottom"
          align="start"
          sideOffset={6}
          collisionPadding={12}
          aria-label={ariaLabel}
          className={cn(
            'z-50 max-h-[var(--radix-popover-content-available-height)] overflow-y-auto rounded-[10px] border bg-popover p-3 text-popover-foreground shadow-[0_1px_2px_rgba(16,18,23,0.06),0_8px_24px_-8px_rgba(16,18,23,0.25)] outline-none animate-in fade-in zoom-in-95 duration-150 motion-reduce:animate-none',
            widthClassName,
          )}
        >
          {children}
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  );
}
