// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useId, type ReactElement, type ReactNode } from 'react';
import { ChevronRight } from 'lucide-react';
import { cn } from 'cn';

interface CollapsibleSectionProps {
  title: string;
  /** What the section holds in a few words, shown on its header so a folded section still informs. */
  summary?: ReactNode;
  isOpen: boolean;
  onToggle: (isOpen: boolean) => void;
  children: ReactNode;
}

/** A titled part of a column that folds to its header, which stays pinned at the top while the column scrolls. */
export function CollapsibleSection({ title, summary, isOpen, onToggle, children }: CollapsibleSectionProps): ReactElement {
  const bodyId = useId();
  return (
    <section aria-label={title} className="border-t border-line">
      <h2 className="sticky top-0 z-10 m-0 bg-background">
        <button
          type="button"
          aria-expanded={isOpen}
          aria-controls={bodyId}
          onClick={() => onToggle(!isOpen)}
          className="flex min-h-11 w-full items-center gap-2 px-5 text-left text-[12.5px] font-semibold text-foreground hover:bg-muted/50 focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-ring"
        >
          <ChevronRight aria-hidden="true" className={cn('size-3.5 flex-none text-muted-foreground transition-transform', isOpen && 'rotate-90')} />
          {title}
          {summary !== undefined && <span className="ml-auto flex min-w-0 items-center gap-1.5 truncate text-xs font-normal text-muted-foreground">{summary}</span>}
        </button>
      </h2>
      <div id={bodyId} hidden={!isOpen}>
        {children}
      </div>
    </section>
  );
}
