// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';

/** One measure of a recap: its name on the left, its value on the right, inside a `dl`. */
export function RecapRow({ term, value }: { term: string; value: string }): ReactElement {
  return (
    <div className="flex items-baseline justify-between gap-4">
      <dt className="text-muted-foreground">{term}</dt>
      <dd className="m-0 text-right tabular-nums">{value}</dd>
    </div>
  );
}
