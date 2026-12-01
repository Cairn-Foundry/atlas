// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useCallback, useState } from 'react';

function readFlag(key: string, fallback: boolean): boolean {
  try {
    const stored = window.localStorage.getItem(key);
    return stored === null ? fallback : stored === 'true';
  } catch {
    return fallback;
  }
}

/**
 * A yes or no the page remembers across launches, such as a folded section. A storage out of
 * reach only costs the memory: the flag still works for the visit.
 */
export function useStoredFlag(key: string, fallback: boolean): [boolean, (next: boolean) => void] {
  const [flag, setFlag] = useState(() => readFlag(key, fallback));
  const store = useCallback(
    (next: boolean) => {
      setFlag(next);
      try {
        window.localStorage.setItem(key, String(next));
      } catch {
        // Not remembered: nothing else to do.
      }
    },
    [key],
  );
  return [flag, store];
}
