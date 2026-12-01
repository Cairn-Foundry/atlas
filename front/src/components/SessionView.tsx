// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { lazy, Suspense, useState, type ReactElement } from 'react';
import type { AgentView } from '@/lib/contract';
import { cn } from 'cn';
import { closeAgent, refusalOf, resumeAgent, skipStep } from '@/lib/api-client';
import { BOARD_HASH } from '@/lib/route';
import { elapsedLabel, statusLook } from '@/lib/status';
import { currentStep } from '@/lib/steps';
import { useMessages } from '@/hooks/use-messages';
import { Button } from '@/components/ui/button';
import { AgentReportPanel } from './AgentReportPanel';
import { ArchiveButton } from './ArchiveButton';
import { MergeRequestStrip } from './MergeRequestStrip';
import { PlanApprovalPanel } from './PlanApprovalPanel';
import { STATUS_TONE } from './status-tone';

/** Secondary actions of the header bar. */
const HEADER_ACTION_CLASS = 'h-11 px-3 text-[13px] font-normal';

const AgentTerminal = lazy(() => import('./AgentTerminal').then((module) => ({ default: module.AgentTerminal })));

function SessionTag({ children, isMono = false }: { children: string; isMono?: boolean }): ReactElement {
  return (
    <span className={cn('inline-block rounded-full border border-line bg-card px-2.5 py-0.5 text-xs text-muted-foreground', isMono && 'font-mono')}>
      {children}
    </span>
  );
}

type Pane = 'plan' | 'report' | 'terminal';

interface SessionViewProps {
  agent: AgentView;
  agents: readonly AgentView[];
  now: number;
  onBack: () => void;
  onOpenAgent: (agentId: string) => void;
}

export function SessionView({ agent, agents, now, onBack, onOpenAgent }: SessionViewProps): ReactElement {
  const messages = useMessages();
  const [error, setError] = useState<string | null>(null);
  const [isPending, setIsPending] = useState(false);
  /** The pane the master picked; until then, a plan to decide on, else the report when the session is closed, else the terminal. */
  const [chosenPane, setChosenPane] = useState<Pane | null>(null);
  const stepName = currentStep(agent)?.name ?? null;
  const look = statusLook(agent.status, messages);
  const elapsed = elapsedLabel(agent, now);
  const hasLiveSession = agent.liveSessionId !== null;
  // `?? null`: a daemon older than the front sends no report and no plan at all.
  const report = agent.report ?? null;
  const pendingPlan = agent.pendingPlan ?? null;
  const panes: Pane[] = [
    ...(pendingPlan === null ? [] : ['plan' as const]),
    ...(report === null ? [] : ['report' as const]),
    'terminal',
  ];
  const defaultPane: Pane = pendingPlan !== null ? 'plan' : report !== null && !hasLiveSession ? 'report' : 'terminal';
  const pane: Pane = chosenPane !== null && panes.includes(chosenPane) ? chosenPane : defaultPane;

  const run = (action: (agentId: string) => Promise<void>, failure: string): void => {
    setError(null);
    // A second click while the first call runs would be refused, and shown as a failure of the first.
    setIsPending(true);
    action(agent.id)
      // What the daemon refused says more than "it failed": the master reads why.
      .catch((cause: unknown) => setError(refusalOf(cause) ?? failure))
      .finally(() => setIsPending(false));
  };

  return (
    <main className="flex min-h-[560px] min-w-0 flex-1 flex-col bg-terminal lg:min-h-0">
      <div className="flex min-h-[52px] flex-none flex-wrap items-center justify-between gap-x-3 border-b border-line bg-background py-1 pl-4 pr-3 sm:pl-6">
        <nav aria-label={messages.session.breadcrumbLabel} className="flex min-w-0 items-center gap-2 text-sm">
          <a
            href={BOARD_HASH}
            onClick={(event) => {
              event.preventDefault();
              onBack();
            }}
            className="flex min-h-11 items-center text-muted-foreground no-underline hover:text-foreground"
          >
            {messages.session.factory}
          </a>
          <span aria-hidden="true" className="text-border">
            /
          </span>
          {agent.title !== agent.ticketRef && <span className="truncate font-medium">{agent.title}</span>}
          <span className="font-mono text-xs text-muted-foreground">{agent.ticketRef}</span>
        </nav>
        <div className="flex items-center gap-2 text-[13px]">
          <Button
            variant={hasLiveSession ? 'ghost' : 'default'}
            className={cn('h-11 px-4 text-[13px]', hasLiveSession ? 'font-normal' : 'font-medium')}
            disabled={hasLiveSession || isPending}
            onClick={() => run(resumeAgent, messages.session.resumeFailed)}
          >
            {messages.session.resume}
          </Button>
          <div className="flex items-center gap-1 rounded-lg border border-line px-1">
            <Button
              variant="ghost"
              className={HEADER_ACTION_CLASS}
              disabled={!hasLiveSession || isPending}
              onClick={() => run(closeAgent, messages.session.closeFailed)}
            >
              {messages.session.close}
            </Button>
            {agent.stepId === 'address-threads' && (
              <Button
                variant="ghost"
                className={HEADER_ACTION_CLASS}
                disabled={isPending}
                onClick={() => run(skipStep, messages.session.skipFailed)}
              >
                {messages.session.skip}
              </Button>
            )}
            {agent.status === 'done' && <ArchiveButton agentId={agent.id} variant="ghost" className={HEADER_ACTION_CLASS} />}
          </div>
        </div>
      </div>
      <div className="flex flex-none flex-wrap items-center gap-x-4 gap-y-2 border-b border-line bg-background py-2 pl-4 pr-3 sm:pl-6">
        {stepName !== null && <span className="text-base font-semibold">{stepName}</span>}
        <span className="text-[13px] text-muted-foreground" title={agent.statusReason ?? undefined}>
          <span className={cn('font-medium', STATUS_TONE[agent.status].text)}>{look.phrase}</span>
          {elapsed !== null && messages.session.since(elapsed)}
        </span>
        <ul aria-label={messages.session.tagsLabel} className="m-0 flex list-none flex-wrap items-center gap-1.5 p-0">
          {[agent.repoName, ...agent.extraRepos].map((repoName) => (
            <li key={repoName}>
              <SessionTag>{repoName}</SessionTag>
            </li>
          ))}
          {/* The branch is empty until the agent has called work_on_branch. */}
          {agent.branch !== '' && (
            <li>
              <SessionTag isMono>{agent.branch}</SessionTag>
            </li>
          )}
        </ul>
      </div>
      <MergeRequestStrip agent={agent} />
      {error !== null && (
        <p role="alert" className="m-0 bg-background px-6 pb-2 text-xs text-blocked-text">
          {error}
        </p>
      )}
      {panes.length > 1 && (
        <div role="tablist" aria-label={messages.session.panesLabel} className="flex flex-none gap-1 border-b border-line bg-background px-3 sm:px-5">
          {panes.map((candidate) => (
            <button
              key={candidate}
              type="button"
              role="tab"
              aria-selected={pane === candidate}
              onClick={() => setChosenPane(candidate)}
              className={cn(
                '-mb-px min-h-11 border-b-2 px-3 text-[13px] transition-colors',
                pane === candidate ? 'border-foreground font-medium text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground',
              )}
            >
              {messages.session.pane[candidate]}
            </button>
          ))}
        </div>
      )}
      {pane === 'plan' && pendingPlan !== null ? (
        <div role="tabpanel" aria-label={messages.session.pane.plan} className="min-h-0 flex-1 overflow-y-auto bg-background">
          {/* A new version starts over: no comment or refusal left from the one before. */}
          <PlanApprovalPanel
            key={`${pendingPlan.stepId}-${pendingPlan.version}`}
            agentId={agent.id}
            plan={pendingPlan}
            agents={agents}
            now={now}
            onOpenAgent={onOpenAgent}
          />
        </div>
      ) : pane === 'report' && report !== null ? (
        <div role="tabpanel" aria-label={messages.session.pane.report} className="min-h-0 flex-1 overflow-y-auto bg-background">
          <AgentReportPanel report={report} agents={agents} now={now} onOpenAgent={onOpenAgent} />
        </div>
      ) : (
      <div className="min-h-0 flex-1 px-4 pb-6 pt-5 sm:px-7">
        {agent.liveSessionId === null ? (
          <p className="m-0 font-mono text-[13px] leading-[21px] text-terminal-foreground/70">
            {messages.session.closedNotice}
          </p>
        ) : (
          <Suspense fallback={null}>
            <AgentTerminal agentId={agent.id} sessionId={agent.liveSessionId} />
          </Suspense>
        )}
      </div>
      )}
    </main>
  );
}
