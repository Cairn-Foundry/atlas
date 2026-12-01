// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useState, type ReactElement } from 'react';
import { Check, ChevronLeft, Copy } from 'lucide-react';
import { cn } from 'cn';
import type { AgentStatus, AgentView } from '@/lib/contract';
import { writeClipboardText } from '@/lib/clipboard';
import { byAttention, mergeRequestLoop, mergeRequestProgress, mergeRequestReference } from '@/lib/merge-requests';
import { BOARD_HASH } from '@/lib/route';
import { elapsedLabel } from '@/lib/status';
import { formatTokens, weightedTokens } from '@/lib/steps';
import { formatDuration } from '@/lib/time';
import { formatCount } from '@/lib/usage';
import { useBricks } from '@/hooks/use-bricks';
import { useMessages } from '@/hooks/use-messages';
import { useStoredFlag } from '@/hooks/use-stored-flag';
import { CollapsibleSection } from './CollapsibleSection';
import { MergeRequestLoopLine, PipelineDot } from './MergeRequestSummary';
import { RecapRow } from './RecapRow';
import { SessionTimeline } from './SessionTimeline';

const COPIED_FEEDBACK_MS = 1500;

const STATUS_PILL: Record<AgentStatus, { pill: string; dot: string; label: string }> = {
  ['working']: { pill: 'border-working/30 bg-working/10', dot: 'bg-working motion-safe:animate-pulse', label: 'text-working' },
  ['waiting']: { pill: 'border-waiting-border bg-waiting/10', dot: 'bg-waiting', label: 'text-waiting-text' },
  ['blocked']: { pill: 'border-blocked-border bg-blocked/10', dot: 'bg-blocked', label: 'text-blocked-text' },
  ['done']: { pill: 'border-border bg-card', dot: '', label: 'text-foreground' },
};

function StatusPill({ agent, now }: { agent: AgentView; now: number }): ReactElement {
  const messages = useMessages();
  const tone = STATUS_PILL[agent.status];
  const elapsed = elapsedLabel(agent, now);
  return (
    <p
      title={agent.statusReason ?? undefined}
      className={cn('m-0 inline-flex h-7 items-center gap-2 self-start rounded-full border px-2.5 text-[12.5px]', tone.pill)}
    >
      {agent.status === 'done' ? (
        <Check aria-hidden="true" className="size-3.5" strokeWidth={2.5} />
      ) : (
        <span aria-hidden="true" className={cn('size-[7px] rounded-full', tone.dot)} />
      )}
      <span className={cn('font-medium', tone.label)}>{messages.session.statusLabel[agent.status]}</span>
      {elapsed !== null && <span className="tabular-nums text-muted-foreground">{elapsed}</span>}
    </p>
  );
}

function BranchLine({ branch }: { branch: string }): ReactElement {
  const messages = useMessages();
  const [isCopied, setIsCopied] = useState(false);
  useEffect(() => {
    if (!isCopied) return undefined;
    const timer = setTimeout(() => setIsCopied(false), COPIED_FEEDBACK_MS);
    return () => clearTimeout(timer);
  }, [isCopied]);
  return (
    <div className="flex items-center justify-between gap-2 rounded-lg border border-line py-0.5 pl-2.5 pr-0.5">
      <span className="min-w-0 truncate font-mono text-xs text-subtle" title={branch}>
        {branch}
      </span>
      <button
        type="button"
        aria-label={isCopied ? messages.session.branchCopied : messages.session.copyBranch}
        onClick={() => void writeClipboardText(branch).then(() => setIsCopied(true), () => undefined)}
        className="flex size-9 flex-none items-center justify-center rounded-md text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring"
      >
        {isCopied ? <Check aria-hidden="true" className="size-3.5" /> : <Copy aria-hidden="true" className="size-3.5" />}
      </button>
    </div>
  );
}

interface SessionSidebarProps {
  agent: AgentView;
  now: number;
  selectedStepId: string | null;
  onSelectStep: (stepId: string) => void;
  onBack: () => void;
}

/**
 * The column of the session: who the agent is and how it is doing, then its workflow, merge
 * requests, code and usage in sections the master folds, remembered for every agent.
 */
export function SessionSidebar({ agent, now, selectedStepId, onSelectStep, onBack }: SessionSidebarProps): ReactElement {
  const messages = useMessages();
  const text = messages.session;
  const bricks = useBricks();
  const [isStepsOpen, setIsStepsOpen] = useStoredFlag('atlas-session-steps-open', true);
  const [isMergeRequestsOpen, setIsMergeRequestsOpen] = useStoredFlag('atlas-session-merge-requests-open', true);
  const [isCodeOpen, setIsCodeOpen] = useStoredFlag('atlas-session-code-open', true);
  const [isUsageOpen, setIsUsageOpen] = useStoredFlag('atlas-session-usage-open', false);

  const mergeRequests = byAttention(agent.mergeRequests);
  const failedCount = mergeRequests.filter((mergeRequest) => mergeRequest.pipeline === 'failed').length;
  const failedKey = mergeRequests
    .filter((mergeRequest) => mergeRequest.pipeline === 'failed')
    .map((mergeRequest) => mergeRequest.url)
    .join('\n');
  const projects = [agent.repoName, ...agent.extraRepos];
  const { summary } = agent;
  const tokens = summary.tokens === null ? null : formatTokens(weightedTokens(summary.tokens), messages);
  const count = (value: number) => formatCount(value, messages.locale);
  const duration = (value: number | null) => (value === null ? messages.steps.recap.notMeasured : formatDuration(value));

  // A pipeline that fails is never left hidden in a folded section.
  useEffect(() => {
    if (failedKey !== '') setIsMergeRequestsOpen(true);
  }, [failedKey, setIsMergeRequestsOpen]);

  return (
    <aside
      aria-label={text.sidebarLabel}
      className="flex min-h-0 flex-none flex-col border-b border-line bg-background lg:w-[300px] lg:border-b-0 lg:border-r"
    >
      <header className="flex flex-none flex-col gap-2 px-5 pb-4 pt-4">
        <nav aria-label={text.breadcrumbLabel} className="flex min-w-0 items-center gap-2 text-[12.5px] text-muted-foreground">
          <a
            href={BOARD_HASH}
            onClick={(event) => {
              event.preventDefault();
              onBack();
            }}
            className="-ml-1 flex min-h-8 items-center gap-0.5 rounded px-1 text-muted-foreground no-underline hover:text-foreground focus-visible:outline-2 focus-visible:outline-ring"
          >
            <ChevronLeft aria-hidden="true" className="size-3.5" />
            {text.factory}
          </a>
          <span aria-hidden="true">/</span>
          <span className="truncate font-mono text-subtle">{agent.ticketRef}</span>
        </nav>
        {agent.title !== agent.ticketRef && <h1 className="m-0 text-[19px] font-semibold leading-[25px] tracking-[-0.2px]">{agent.title}</h1>}
        <StatusPill agent={agent} now={now} />
      </header>

      <div className="max-h-[50dvh] min-h-0 flex-1 overflow-y-auto lg:max-h-none">
        <CollapsibleSection
          title={text.section.steps}
          summary={text.stepsSummary(summary.doneStepCount, summary.stepCount)}
          isOpen={isStepsOpen}
          onToggle={setIsStepsOpen}
        >
          <SessionTimeline agent={agent} bricks={bricks} now={now} selectedStepId={selectedStepId} onSelectStep={onSelectStep} />
        </CollapsibleSection>

        <CollapsibleSection
          title={text.section.mergeRequests}
          summary={
            failedCount > 0 ? (
              <>
                {count(mergeRequests.length)},<span aria-hidden="true" className="size-[7px] rounded-full bg-blocked" />
                <span className="text-blocked-text">{text.failedCount(failedCount)}</span>
              </>
            ) : (
              count(mergeRequests.length)
            )
          }
          isOpen={isMergeRequestsOpen}
          onToggle={setIsMergeRequestsOpen}
        >
          {mergeRequests.length === 0 ? (
            <p className="m-0 px-5 pb-4 text-[13px] text-muted-foreground">{text.noMergeRequest}</p>
          ) : (
            <div className="flex flex-col gap-2 px-3 pb-3">
              <ul className="m-0 flex list-none flex-col gap-0.5 p-0">
                {mergeRequests.map((mergeRequest) => (
                  <li key={mergeRequest.url}>
                    <a
                      href={mergeRequest.url}
                      target="_blank"
                      rel="noreferrer"
                      title={mergeRequest.title ?? undefined}
                      className="flex flex-col gap-0.5 rounded-lg px-2.5 py-2 no-underline hover:bg-muted/60 focus-visible:outline-2 focus-visible:outline-ring"
                    >
                      <span className="flex items-center justify-between gap-2 text-[12.5px]">
                        <span className="min-w-0 truncate font-mono text-foreground">{mergeRequestReference(mergeRequest)}</span>
                        {mergeRequest.pipeline !== null && (
                          <span
                            className={cn(
                              'flex flex-none items-center gap-1.5 text-xs',
                              mergeRequest.pipeline === 'failed' ? 'text-blocked-text' : 'text-muted-foreground',
                            )}
                          >
                            <PipelineDot pipeline={mergeRequest.pipeline} />
                            {mergeRequest.state !== null && mergeRequest.state !== 'open'
                              ? messages.mergeRequest.state[mergeRequest.state]
                              : messages.mergeRequest.pipeline[mergeRequest.pipeline]}
                          </span>
                        )}
                      </span>
                      <span className={cn('truncate text-xs', mergeRequest.pendingThreads > 0 ? 'text-waiting-text' : 'text-muted-foreground')}>
                        {mergeRequestProgress(mergeRequest, messages.mergeRequest)}
                      </span>
                      {mergeRequest.readError !== null && (
                        <span className="text-xs text-blocked-text">{messages.mergeRequest.readError(mergeRequest.readError)}</span>
                      )}
                    </a>
                  </li>
                ))}
              </ul>
              <div className="px-2.5">
                <MergeRequestLoopLine loop={mergeRequestLoop(agent, bricks)} />
              </div>
            </div>
          )}
        </CollapsibleSection>

        <CollapsibleSection title={text.section.code} summary={text.repoCount(projects.length)} isOpen={isCodeOpen} onToggle={setIsCodeOpen}>
          <div className="flex flex-col gap-3 px-5 pb-4">
            {/* The branch is empty until the agent has called work_on_branch. */}
            {agent.branch === '' ? (
              <dl className="m-0 text-[13px]">
                <RecapRow term={text.branch} value={text.noBranch} />
              </dl>
            ) : (
              <BranchLine branch={agent.branch} />
            )}
            <ul aria-label={text.projects} className="m-0 flex list-none flex-col gap-1 p-0 text-[13px]">
              {projects.map((project) => (
                <li key={project} className="truncate">
                  {project}
                </li>
              ))}
            </ul>
          </div>
        </CollapsibleSection>

        <CollapsibleSection title={text.section.usage} summary={tokens === null ? duration(summary.activeMs) : text.tokens(tokens)} isOpen={isUsageOpen} onToggle={setIsUsageOpen}>
          <div className="flex flex-col gap-2 px-5 pb-4">
            <dl className="m-0 flex flex-col gap-1 text-[13px]">
              <RecapRow term={messages.steps.recap.activeTime} value={duration(summary.activeMs)} />
              <RecapRow term={messages.workflowSummary.waitTime} value={duration(summary.waitMs)} />
              <RecapRow term={messages.steps.recap.tokens} value={tokens ?? messages.steps.recap.notMeasured} />
              <RecapRow term={messages.steps.recap.toolCalls} value={summary.toolCalls === null ? messages.steps.recap.notMeasured : count(summary.toolCalls)} />
            </dl>
            <p className="m-0 text-xs text-muted-foreground">{messages.workflowSummary.closedStepsOnly}</p>
          </div>
        </CollapsibleSection>
      </div>
    </aside>
  );
}
