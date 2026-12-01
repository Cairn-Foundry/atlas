// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useState, type ReactElement } from 'react';
import type { ArchivedWorkflowView } from '@/lib/contract';
import { fetchArchivedWorkflows, restoreAgent } from '@/lib/api-client';
import { formatDateTime } from '@/lib/time';
import { useMessages } from '@/hooks/use-messages';
import { Button } from '@/components/ui/button';

interface ArchivedRowProps {
  workflow: ArchivedWorkflowView;
  onRestored: (agentId: string) => void;
}

function ArchivedRow({ workflow, onRestored }: ArchivedRowProps): ReactElement {
  const messages = useMessages();
  const text = messages.board.archives;
  const [isRestoring, setIsRestoring] = useState(false);
  const [hasFailed, setHasFailed] = useState(false);
  const restore = (): void => {
    setIsRestoring(true);
    setHasFailed(false);
    restoreAgent(workflow.id)
      .then(() => onRestored(workflow.id))
      .catch(() => {
        setHasFailed(true);
        setIsRestoring(false);
      });
  };
  return (
    <li className="flex flex-col gap-1 py-2">
      <div className="flex items-start justify-between gap-3">
        <div className="flex min-w-0 flex-col gap-0.5">
          <span className="break-words text-xs font-medium">
            {workflow.ticketRef} {workflow.title}
          </span>
          <span className="break-words text-[11px] text-muted-foreground">{workflow.repoName}</span>
          <span className="text-[11px] text-muted-foreground">
            {text.archivedOn(formatDateTime(workflow.archivedAt, messages.locale))}
          </span>
        </div>
        <Button variant="outline" size="sm" disabled={isRestoring} onClick={restore} className="flex-none text-xs">
          {text.restore}
        </Button>
      </div>
      {hasFailed && (
        <p role="alert" className="m-0 text-[11px] text-blocked-text">
          {text.restoreFailed}
        </p>
      )}
    </li>
  );
}

/** The workflows taken off the board, the most recently archived first, each one restorable. */
export function ArchivedWorkflows(): ReactElement {
  const text = useMessages().board.archives;
  /** Null while the list is being read, then the list or, when the read failed, undefined. */
  const [workflows, setWorkflows] = useState<ArchivedWorkflowView[] | null | undefined>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    // An answer that comes back after a later read was asked is dropped.
    let isStale = false;
    setWorkflows(null);
    fetchArchivedWorkflows()
      .then((list) => {
        if (!isStale) setWorkflows(list);
      })
      .catch(() => {
        if (!isStale) setWorkflows(undefined);
      });
    return () => {
      isStale = true;
    };
  }, [attempt]);

  const [query, setQuery] = useState('');
  const needle = query.trim().toLowerCase();
  const shown =
    workflows?.filter((workflow) => `${workflow.ticketRef} ${workflow.title} ${workflow.repoName}`.toLowerCase().includes(needle)) ?? [];

  return (
    <div className="flex min-h-0 flex-1 flex-col gap-3 p-4">
      <input
        type="search"
        value={query}
        onChange={(event) => setQuery(event.target.value)}
        aria-label={text.search}
        placeholder={text.search}
        className="h-9 w-full flex-none rounded-md border border-line bg-background px-3 text-xs outline-none placeholder:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring"
      />
      {workflows === null && (
        <p role="status" className="m-0 text-xs text-muted-foreground">
          {text.loading}
        </p>
      )}
      {workflows === undefined && (
        <div className="flex items-center justify-between gap-4">
          <p role="alert" className="m-0 text-xs text-blocked-text">
            {text.failed}
          </p>
          <Button variant="outline" size="sm" onClick={() => setAttempt((previous) => previous + 1)} className="flex-none text-xs">
            {text.retry}
          </Button>
        </div>
      )}
      {workflows?.length === 0 && <p className="m-0 text-xs text-muted-foreground">{text.empty}</p>}
      {workflows !== null && workflows !== undefined && workflows.length > 0 && shown.length === 0 && (
        <p className="m-0 text-xs text-muted-foreground">{text.noMatch}</p>
      )}
      {shown.length > 0 && (
        <ul className="m-0 flex min-h-0 list-none flex-col divide-y divide-line overflow-y-auto p-0">
          {shown.map((workflow) => (
            <ArchivedRow
              key={workflow.id}
              workflow={workflow}
              onRestored={(agentId) => setWorkflows((previous) => previous?.filter((entry) => entry.id !== agentId))}
            />
          ))}
        </ul>
      )}
    </div>
  );
}
