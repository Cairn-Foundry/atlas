// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';
import { cn } from 'cn';

const PATHS = {
  question: 'M8 14a6 6 0 1 0 0-12 6 6 0 0 0 0 12zM6.3 6.2a1.8 1.8 0 1 1 2.4 1.7c-.5.2-.7.6-.7 1.1M8 11.2v.1',
  blocked: 'M8 14a6 6 0 1 0 0-12 6 6 0 0 0 0 12zM3.8 3.8l8.4 8.4',
  plan: 'M4 2.5h8v11H4zM6 6h4M6 8.5h4M6 11h2',
  pause: 'M8 14a6 6 0 1 0 0-12 6 6 0 0 0 0 12zM6.5 6v4M9.5 6v4',
  warning: 'M8 2.5l6 11H2zM8 6.5v3M8 11.6v.1',
  repository: 'M4 13.5V3a.5.5 0 0 1 .5-.5H12v9H5a1 1 0 0 0 0 2h7',
  note: 'M4 2.5h8v11l-4-2.8-4 2.8z',
  catalogue: 'M3 3.5h3.5L8 5l1.5-1.5H13v9H9.5L8 14l-1.5-1.5H3zM8 5v9',
  launch: 'M5 3.5l7 4.5-7 4.5z',
  check: 'M3 8.5l3.2 3.2L13 4.8',
  decision: 'M4 2.5v11M4 9c0-3 8-1.5 8-6.5M9.5 4.5L12 2.5l2 2.5',
  workflow: 'M3 5h8L9 3M13 11H5l2 2',
  mergeRequest:
    'M4.5 5v6M4.5 5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM4.5 14a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM11.5 14a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3zM11.5 11V7L9 4.5',
  chevron: 'M6 4l4 4-4 4',
} as const;

export type CardIconName = keyof typeof PATHS;

/** A line icon of the cards, in the text colour; decorative, the words beside it carry the meaning. */
export function CardIcon({ name, size, className }: { name: CardIconName; size: number; className?: string | undefined }): ReactElement {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      aria-hidden="true"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={cn('flex-none', className)}
    >
      <path d={PATHS[name]} />
    </svg>
  );
}
