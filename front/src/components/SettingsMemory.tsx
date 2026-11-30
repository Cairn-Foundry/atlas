// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useState, type ReactElement } from 'react';
import { fetchGlobalNotes } from '@/lib/api-client';
import { useMessages } from '@/hooks/use-messages';
import { Button } from '@/components/ui/button';
import { NoteList } from './NoteList';

/** The global memory, read-only: only the orchestrator changes it. Read again each time the tab is shown. */
export function SettingsMemory(): ReactElement {
  const text = useMessages().settings.memory;
  const [notes, setNotes] = useState<string[] | null>(null);
  const [hasFailed, setHasFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    // An answer that comes back after a later read was asked is dropped.
    let isStale = false;
    setHasFailed(false);
    fetchGlobalNotes()
      .then((answer) => {
        if (!isStale) setNotes(answer);
      })
      .catch(() => {
        if (!isStale) setHasFailed(true);
      });
    return () => {
      isStale = true;
    };
  }, [attempt]);

  return (
    <div className="flex flex-col">
      <p className="m-0 border-b border-line px-6 py-3 text-xs text-muted-foreground">
        {text.hint} {text.changeHint}
      </p>
      {hasFailed && (
        <div className="flex items-center justify-between gap-4 px-6 pt-3">
          <p role="alert" className="m-0 text-xs text-blocked-text">
            {text.failed}
          </p>
          <Button variant="outline" size="sm" onClick={() => setAttempt((previous) => previous + 1)} className="flex-none text-xs">
            {text.retry}
          </Button>
        </div>
      )}
      {notes === null && !hasFailed && (
        <p role="status" className="m-0 px-6 py-3 text-xs text-muted-foreground">
          {text.loading}
        </p>
      )}
      {notes?.length === 0 && <p className="m-0 px-6 py-3 text-xs text-muted-foreground">{text.empty}</p>}
      {notes !== null && notes.length > 0 && (
        <div className="px-6 py-3">
          <NoteList notes={notes} />
        </div>
      )}
    </div>
  );
}
