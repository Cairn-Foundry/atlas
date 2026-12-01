// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { lazy, Suspense, useState, type ReactElement } from 'react';
import { X } from 'lucide-react';
import type { AgentView } from '@/lib/contract';
import { cn } from 'cn';
import { closeAgent, refusalOf, resumeAgent, skipStep } from '@/lib/api-client';
import { passLabel } from '@/lib/steps';
import { useMessages } from '@/hooks/use-messages';
import { Button } from '@/components/ui/button';
import { AgentReportPanel } from './AgentReportPanel';
import { ArchiveButton } from './ArchiveButton';
import { PlanApprovalPanel } from './PlanApprovalPanel';
import { SessionSidebar } from './SessionSidebar';
import { StepRecap } from './StepRecap';

const ACTION_CLASS = 'h-9 px-3.5 text-[13px]';

const AgentTerminal = lazy(() => import('./AgentTerminal').then((module) => ({ default: module.AgentTerminal })));

/** `step`: the recap of a closed step the master picked in the timeline. */
type Pane = 'plan' | 'report' | 'terminal' | 'step';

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
  const [selectedStepId, setSelectedStepId] = useState<string | null>(null);
  const hasLiveSession = agent.liveSessionId !== null;
  // `?? null`: a daemon older than the front sends no report and no plan at all.
  const report = agent.report ?? null;
  const pendingPlan = agent.pendingPlan ?? null;
  const selectedStep = agent.steps.find((step) => step.id === selectedStepId && step.state === 'done') ?? null;
  const panes: Pane[] = [
    ...(pendingPlan === null ? [] : ['plan' as const]),
    ...(report === null ? [] : ['report' as const]),
    'terminal',
    ...(selectedStep === null ? [] : ['step' as const]),
  ];
  const defaultPane: Pane = pendingPlan !== null ? 'plan' : report !== null && !hasLiveSession ? 'report' : 'terminal';
  const pane: Pane = chosenPane !== null && panes.includes(chosenPane) ? chosenPane : defaultPane;
  const stepTitle = selectedStep === null ? null : [selectedStep.name, passLabel(selectedStep.pass, messages)].filter(Boolean).join(', ');

  const run = (action: (agentId: string) => Promise<void>, failure: string): void => {
    setError(null);
    // A second click while the first call runs would be refused, and shown as a failure of the first.
    setIsPending(true);
    action(agent.id)
      // What the daemon refused says more than "it failed": the master reads why.
      .catch((cause: unknown) => setError(refusalOf(cause) ?? failure))
      .finally(() => setIsPending(false));
  };

  const selectStep = (stepId: string): void => {
    setSelectedStepId(stepId);
    setChosenPane('step');
  };

  const closeStep = (): void => {
    setSelectedStepId(null);
    setChosenPane(null);
  };

  const tabLabel = (candidate: Pane): string => (candidate === 'step' ? (stepTitle ?? '') : messages.session.pane[candidate]);

  return (
    <main className="flex min-h-[560px] min-w-0 flex-1 flex-col bg-background lg:min-h-0 lg:flex-row">
      <SessionSidebar agent={agent} now={now} selectedStepId={pane === 'step' ? selectedStepId : null} onSelectStep={selectStep} onBack={onBack} />
      <section aria-label={messages.session.panesLabel} className="flex min-h-[480px] min-w-0 flex-1 flex-col lg:min-h-0">
        <div className="flex flex-none flex-wrap items-end justify-between gap-x-4 border-b border-line pl-4 pr-3 pt-2 sm:pl-7">
          {panes.length > 1 ? (
            <div role="tablist" aria-label={messages.session.panesLabel} className="-mb-px flex min-w-0 items-end gap-5 overflow-x-auto">
              {panes.map((candidate) => (
                <span key={candidate} className="flex flex-none items-center">
                  <button
                    type="button"
                    role="tab"
                    aria-selected={pane === candidate}
                    onClick={() => setChosenPane(candidate)}
                    className={cn(
                      'flex min-h-11 items-center gap-2 border-b-2 px-0.5 text-[13px] font-medium transition-colors',
                      pane === candidate ? 'border-foreground text-foreground' : 'border-transparent text-muted-foreground hover:text-foreground',
                    )}
                  >
                    {candidate === 'plan' && <span aria-hidden="true" className="size-1.5 rounded-full bg-waiting" />}
                    {tabLabel(candidate)}
                  </button>
                  {candidate === 'step' && (
                    <button
                      type="button"
                      aria-label={messages.session.closeStep}
                      onClick={closeStep}
                      className="ml-1 flex size-7 items-center justify-center rounded text-muted-foreground hover:bg-muted hover:text-foreground"
                    >
                      <X aria-hidden="true" className="size-3.5" />
                    </button>
                  )}
                </span>
              ))}
            </div>
          ) : (
            <span />
          )}
          <div className="flex flex-wrap items-center gap-2 py-2">
            {agent.stepId === 'address-threads' && (
              <Button variant="outline" className={ACTION_CLASS} disabled={isPending} onClick={() => run(skipStep, messages.session.skipFailed)}>
                {messages.session.skip}
              </Button>
            )}
            {hasLiveSession ? (
              <Button variant="outline" className={ACTION_CLASS} disabled={isPending} onClick={() => run(closeAgent, messages.session.closeFailed)}>
                {messages.session.close}
              </Button>
            ) : (
              <Button
                variant={agent.status === 'done' ? 'outline' : 'default'}
                className={ACTION_CLASS}
                disabled={isPending}
                onClick={() => run(resumeAgent, messages.session.resumeFailed)}
              >
                {messages.session.resume}
              </Button>
            )}
            {agent.status === 'done' && <ArchiveButton agentId={agent.id} variant="default" className={ACTION_CLASS} />}
          </div>
        </div>
        {error !== null && (
          <p role="alert" className="m-0 border-b border-line px-4 py-2 text-xs text-blocked-text sm:px-7">
            {error}
          </p>
        )}
        {pane === 'plan' && pendingPlan !== null ? (
          <div role="tabpanel" aria-label={tabLabel('plan')} className="flex min-h-0 flex-1 flex-col">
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
          <div role="tabpanel" aria-label={tabLabel('report')} className="min-h-0 flex-1 overflow-y-auto">
            <AgentReportPanel report={report} agents={agents} now={now} onOpenAgent={onOpenAgent} />
          </div>
        ) : pane === 'step' && selectedStep !== null ? (
          <div role="tabpanel" aria-label={tabLabel('step')} className="min-h-0 flex-1 overflow-y-auto">
            <div className="mx-auto w-full max-w-[720px] px-5 pb-12 pt-6 sm:px-8">
              <StepRecap agent={agent} step={selectedStep} onOpenAgent={onOpenAgent} />
            </div>
          </div>
        ) : (
          <div className="min-h-0 flex-1 bg-terminal px-4 pb-6 pt-5 sm:px-7">
            {agent.liveSessionId === null ? (
              <p className="m-0 font-mono text-[13px] leading-[21px] text-terminal-foreground/70">{messages.session.closedNotice}</p>
            ) : (
              <Suspense fallback={null}>
                <AgentTerminal agentId={agent.id} sessionId={agent.liveSessionId} />
              </Suspense>
            )}
          </div>
        )}
      </section>
    </main>
  );
}
