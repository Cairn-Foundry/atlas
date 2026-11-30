// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';

/** The notes of a memory, one entry each, in the order they are stored. The daemon keeps no note twice. */
export function NoteList({ notes }: { notes: readonly string[] }): ReactElement {
  return (
    <ul className="m-0 flex list-disc flex-col gap-1 pl-4 text-xs">
      {notes.map((note) => (
        <li key={note} className="break-words">
          {note}
        </li>
      ))}
    </ul>
  );
}
