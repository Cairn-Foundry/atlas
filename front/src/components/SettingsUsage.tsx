// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useId, useState, type ReactElement, type ReactNode } from 'react';
import type { StepUsage, UsageAgent, UsageLine, UsageOrchestrator, UsageReport } from '@/lib/contract';
import type { Messages } from '@/lib/messages/fr';
import { fetchUsage } from '@/lib/api-client';
import { formatTokens } from '@/lib/steps';
import { formatDuration } from '@/lib/time';
import { barPercent, formatUsageDay, TOKEN_KINDS, totalTokens, USAGE_PERIODS, type UsagePeriod } from '@/lib/usage';
import { useMessages } from '@/hooks/use-messages';
import { Button } from '@/components/ui/button';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { SEGMENT, SEGMENTS } from './segment-classes';

function tokenDetail(usage: StepUsage, messages: Messages): string {
  const kinds = messages.settings.usage.kinds;
  return TOKEN_KINDS.map((kind) => `${kinds[kind]} ${formatTokens(usage[kind], messages)}`).join(' · ');
}

function Section({ title, children }: { title: string; children: ReactNode }): ReactElement {
  const titleId = useId();
  return (
    <section aria-labelledby={titleId} className="flex flex-col gap-2">
      <h3 id={titleId} className="m-0 text-[13px] font-medium">
        {title}
      </h3>
      {children}
    </section>
  );
}

function Tiles({ tiles }: { tiles: readonly { label: string; value: string }[] }): ReactElement {
  return (
    <dl className="m-0 grid grid-cols-2 gap-2 md:grid-cols-4">
      {tiles.map((tile) => (
        <div key={tile.label} className="flex min-w-0 flex-col rounded-lg bg-secondary/50 px-3 py-2">
          <dt className="text-xs text-muted-foreground">{tile.label}</dt>
          <dd className="m-0 text-base font-semibold tabular-nums">{tile.value}</dd>
        </div>
      ))}
    </dl>
  );
}

/** Lines of one breakdown, each with a bar measured against the one that consumed the most. */
function Breakdown({ title, lines }: { title: string; lines: readonly UsageLine[] }): ReactElement {
  const messages = useMessages();
  const largest = Math.max(0, ...lines.map((line) => totalTokens(line.totals.tokens)));
  return (
    <Section title={title}>
      {lines.length === 0 && <p className="m-0 text-xs text-muted-foreground">{messages.settings.usage.noLine}</p>}
      <ul className="m-0 flex list-none flex-col gap-2 p-0">
        {lines.map((line) => {
          const total = totalTokens(line.totals.tokens);
          return (
            <li key={line.key} className="flex flex-col gap-1">
              <div className="flex items-baseline justify-between gap-4 text-xs">
                <span className="min-w-0 break-words font-medium">{line.label}</span>
                <span className="flex-none tabular-nums">{formatTokens(total, messages)}</span>
              </div>
              <div aria-hidden className="h-1.5 rounded-full bg-secondary">
                <div className="h-full rounded-full bg-foreground/60" style={{ width: `${barPercent(total, largest)}%` }} />
              </div>
              <p className="m-0 text-[11px] text-muted-foreground">{tokenDetail(line.totals.tokens, messages)}</p>
            </li>
          );
        })}
      </ul>
    </Section>
  );
}

function AgentRow({ agent }: { agent: UsageAgent }): ReactElement {
  const messages = useMessages();
  const text = messages.settings.usage;
  return (
    <li className="flex flex-col gap-0.5 py-2">
      <div className="flex items-baseline justify-between gap-4 text-xs">
        <span className="min-w-0 break-words font-medium">
          {agent.ticketRef} {agent.title}
        </span>
        <span className="flex-none tabular-nums">{formatTokens(totalTokens(agent.tokens), messages)}</span>
      </div>
      <p className="m-0 text-[11px] text-muted-foreground">
        {[agent.repoName, agent.isArchived ? text.archived : null, text.times(formatDuration(agent.activeMs), formatDuration(agent.waitMs))]
          .filter((part) => part !== null)
          .join(' · ')}
      </p>
      <p className="m-0 text-[11px] text-muted-foreground">{tokenDetail(agent.tokens, messages)}</p>
    </li>
  );
}

function Orchestrator({ orchestrator }: { orchestrator: UsageOrchestrator }): ReactElement {
  const messages = useMessages();
  const text = messages.settings.usage;
  return (
    <Section title={text.orchestrator}>
      <p className="m-0 text-xs text-muted-foreground">{text.orchestratorHint}</p>
      <p className="m-0 text-xs">
        {[
          text.tokenTotal(formatTokens(totalTokens(orchestrator.tokens), messages)),
          text.runs(orchestrator.runCount),
          text.runDuration(formatDuration(orchestrator.durationMs)),
        ].join(' · ')}
      </p>
      <p className="m-0 text-[11px] text-muted-foreground">{tokenDetail(orchestrator.tokens, messages)}</p>
    </Section>
  );
}

function Report({ report }: { report: UsageReport }): ReactElement {
  const messages = useMessages();
  const text = messages.settings.usage;
  const { totals } = report;
  const tiles = [
    ...TOKEN_KINDS.map((kind) => ({ label: text.kinds[kind], value: formatTokens(totals.tokens[kind], messages) })),
    { label: text.total, value: formatTokens(totalTokens(totals.tokens), messages) },
    { label: text.activeTime, value: formatDuration(totals.activeMs) },
    { label: text.waitTime, value: formatDuration(totals.waitMs) },
    { label: text.agents, value: String(totals.agentCount) },
  ];
  const days = report.days.map((day) => ({ ...day, label: formatUsageDay(day.key, messages.locale) }));
  return (
    <div className="flex flex-col gap-6">
      <Tiles tiles={tiles} />
      {report.stepsWithoutUsage > 0 && <p className="m-0 text-xs text-subtle">{text.withoutUsage(report.stepsWithoutUsage)}</p>}
      <Breakdown title={text.byDay} lines={days} />
      <Breakdown title={text.byModel} lines={report.models} />
      <Breakdown title={text.byProject} lines={report.projects} />
      <Breakdown title={text.byBrick} lines={report.bricks} />
      <Section title={text.topAgents}>
        {report.topAgents.length === 0 && <p className="m-0 text-xs text-muted-foreground">{text.noLine}</p>}
        <ol className="m-0 list-none divide-y divide-line p-0">
          {report.topAgents.map((agent) => (
            <AgentRow key={agent.id} agent={agent} />
          ))}
        </ol>
      </Section>
      <Orchestrator orchestrator={report.orchestrator} />
    </div>
  );
}

/** What the daemon answered for one period; a null report is a read that failed. */
interface Answer {
  period: UsagePeriod;
  report: UsageReport | null;
}

/** What the factory consumed over a period the master picks, added up by the daemon. */
export function SettingsUsage(): ReactElement {
  const text = useMessages().settings.usage;
  const [period, setPeriod] = useState<UsagePeriod>(7);
  /** Cleared on each new read: the figures of one period never show under another. */
  const [answer, setAnswer] = useState<Answer | null>(null);
  const [attempt, setAttempt] = useState(0);

  useEffect(() => {
    // An answer that comes back after a later read was asked is dropped.
    let isStale = false;
    setAnswer(null);
    fetchUsage(period)
      .then((report) => {
        if (!isStale) setAnswer({ period, report });
      })
      .catch(() => {
        if (!isStale) setAnswer({ period, report: null });
      });
    return () => {
      isStale = true;
    };
  }, [period, attempt]);

  // The render that follows a new choice still holds the answer of the previous one.
  const shown = answer?.period === period ? answer : null;

  return (
    <div className="flex flex-col">
      <div className="flex flex-col gap-2 border-b border-line px-6 py-3">
        <ToggleGroup
          type="single"
          value={String(period)}
          // A click on the period shown unselects it: it stays.
          onValueChange={(value) => {
            const picked = USAGE_PERIODS.find((candidate) => String(candidate) === value);
            if (picked !== undefined) setPeriod(picked);
          }}
          aria-label={text.period}
          className={SEGMENTS}
        >
          {USAGE_PERIODS.map((value) => (
            <ToggleGroupItem key={String(value)} value={String(value)} className={SEGMENT}>
              {value === null ? text.allTime : text.lastDays(value)}
            </ToggleGroupItem>
          ))}
        </ToggleGroup>
        <p className="m-0 text-xs text-muted-foreground">{text.scope}</p>
      </div>
      <div className="px-6 py-4">
        {shown === null && (
          <p role="status" className="m-0 text-xs text-muted-foreground">
            {text.loading}
          </p>
        )}
        {shown !== null && shown.report === null && (
          <div className="flex items-center justify-between gap-4">
            <p role="alert" className="m-0 text-xs text-blocked-text">
              {text.failed}
            </p>
            <Button variant="outline" size="sm" onClick={() => setAttempt((previous) => previous + 1)} className="flex-none text-xs">
              {text.retry}
            </Button>
          </div>
        )}
        {shown?.report != null &&
          (shown.report.days.length === 0 ? (
            <p className="m-0 text-xs text-muted-foreground">{text.empty}</p>
          ) : (
            <Report report={shown.report} />
          ))}
      </div>
    </div>
  );
}
