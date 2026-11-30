// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useState, type ReactElement } from 'react';
import type { AgentView, ProjectSummary, ProjectView } from '@/lib/contract';
import { fetchProjects } from '@/lib/api-client';
import { useMessages } from '@/hooks/use-messages';
import { Button } from '@/components/ui/button';
import { NoteList } from './NoteList';

function ProjectRow({ project }: { project: ProjectView }): ReactElement {
  const text = useMessages().settings.projects;
  return (
    <li className="flex flex-col gap-1 py-3">
      <div className="flex items-baseline justify-between gap-4">
        <span className="min-w-0 break-words text-[13px] font-medium">{project.name}</span>
        <span className="flex-none text-xs font-medium text-subtle">{text.agents(project.agentCount)}</span>
      </div>
      <dl className="m-0 grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-0.5 text-xs">
        <dt className="text-muted-foreground">{text.path}</dt>
        <dd className="m-0 break-all font-mono text-[11px] leading-4">{project.path}</dd>
        <dt className="text-muted-foreground">{text.remote}</dt>
        {project.remoteUrl === null ? (
          <dd className="m-0 text-subtle">{text.noRemote}</dd>
        ) : (
          <dd className="m-0 break-all font-mono text-[11px] leading-4">{project.remoteUrl}</dd>
        )}
        <dt className="text-muted-foreground">{text.baseBranch}</dt>
        {project.baseBranch === null ? (
          <dd className="m-0 text-subtle">{text.checkedOutBranch}</dd>
        ) : (
          <dd className="m-0 break-all font-mono text-[11px] leading-4">{project.baseBranch}</dd>
        )}
        <dt className="text-muted-foreground">{text.memory}</dt>
        {project.notes.length === 0 ? (
          <dd className="m-0 text-subtle">{text.noNotes}</dd>
        ) : (
          <dd className="m-0">
            <NoteList notes={project.notes} />
          </dd>
        )}
      </dl>
    </li>
  );
}

interface SettingsProjectsProps {
  /** The projects of the snapshot: a new list means the declared projects may have changed. */
  projects: readonly ProjectSummary[];
  agents: readonly AgentView[];
}

/** The declared projects, as the daemon describes them. */
export function SettingsProjects({ projects, agents }: SettingsProjectsProps): ReactElement {
  const messages = useMessages();
  const text = messages.settings.projects;
  /** The last list the daemon gave, null until it gives one; it stays shown when a later read fails. */
  const [listed, setListed] = useState<ProjectView[] | null>(null);
  const [hasFailed, setHasFailed] = useState(false);
  const [attempt, setAttempt] = useState(0);
  // What of the agents changes the counts: who is on the board, and in which projects. Their other updates are frequent.
  const agentsKey = JSON.stringify(agents.map((agent) => [agent.id, agent.repoName, agent.extraRepos]));

  useEffect(() => {
    // An answer that comes back after a later read was asked is dropped.
    let isStale = false;
    setHasFailed(false);
    fetchProjects()
      .then((answer) => {
        if (!isStale) setListed(answer);
      })
      .catch(() => {
        if (!isStale) setHasFailed(true);
      });
    return () => {
      isStale = true;
    };
  }, [projects, agentsKey, attempt]);

  return (
    <div className="flex flex-col">
      <p className="m-0 border-b border-line px-6 py-3 text-xs text-muted-foreground">
        {text.hint} {messages.settings.memory.changeHint}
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
      {listed === null && !hasFailed && (
        <p role="status" className="m-0 px-6 py-3 text-xs text-muted-foreground">
          {text.loading}
        </p>
      )}
      {listed?.length === 0 && <p className="m-0 px-6 py-3 text-xs text-muted-foreground">{text.empty}</p>}
      <ul className="m-0 list-none divide-y divide-line px-6 pb-4">
        {(listed ?? []).map((project) => (
          <ProjectRow key={project.name} project={project} />
        ))}
      </ul>
    </div>
  );
}
