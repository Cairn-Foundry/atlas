// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactElement } from 'react';
import type { AgentStepView, AgentView } from '@/lib/contract';
import { activeMs, passLabel, weightedTokens } from '@/lib/steps';
import { formatDuration } from '@/lib/time';
import { useMessages } from '@/hooks/use-messages';
import { MarkdownMessage } from './MarkdownMessage';

const numberFormatsByLocale = new Map<string, Intl.NumberFormat>();

function formatCount(count: number, locale: string): string {
  let format = numberFormatsByLocale.get(locale);
  if (format === undefined) {
    format = new Intl.NumberFormat(locale);
    numberFormatsByLocale.set(locale, format);
  }
  return format.format(count);
}

function Row({ term, value }: { term: string; value: string }): ReactElement {
  return (
    <div className="flex items-baseline justify-between gap-4">
      <dt className="text-muted-foreground">{term}</dt>
      <dd className="m-0 text-right tabular-nums">{value}</dd>
    </div>
  );
}

interface StepRecapProps {
  agent: AgentView;
  step: AgentStepView;
  onOpenAgent: (agentId: string) => void;
}

/**
 * What a finished step delivered, the fields its brick asked of the agent as it closed, and what
 * it took: time, model, tools and tokens, each kind apart.
 */
export function StepRecap({ agent, step, onOpenAgent }: StepRecapProps): ReactElement {
  const messages = useMessages();
  const recap = messages.steps.recap;
  const count = (value: number) => formatCount(value, messages.locale);
  const duration = activeMs(step);
  const pass = passLabel(step.pass, messages);
  const usage = step.usage;
  return (
    <div className="flex flex-col gap-3 text-xs">
      <p className="m-0 flex items-baseline gap-2">
        <span className="text-[13px] font-semibold">{step.name}</span>
        {pass !== null && <span className="text-muted-foreground">{pass}</span>}
      </p>
      {step.delivered.length > 0 && (
        <section aria-label={recap.delivered} className="flex flex-col gap-3 border-b pb-3">
          {step.delivered.map((field) => (
            <div key={field.name} className="flex flex-col gap-1">
              <h3 className="m-0 text-xs font-medium text-muted-foreground first-letter:uppercase">{recap.fields[field.name] ?? field.name}</h3>
              <MarkdownMessage text={field.text} agents={[agent]} onOpenAgent={onOpenAgent} />
            </div>
          ))}
        </section>
      )}
      <dl className="m-0 flex flex-col gap-1">
        <Row term={recap.activeTime} value={duration === null ? recap.notMeasured : formatDuration(duration)} />
        {step.waitMs > 0 && <Row term={recap.wait} value={formatDuration(step.waitMs)} />}
        <Row term={recap.model} value={step.model} />
        {step.effort !== null && <Row term={recap.effort} value={step.effort} />}
        <Row term={recap.toolCalls} value={step.toolCalls === null ? recap.notMeasured : count(step.toolCalls)} />
        {step.findings !== null && <Row term={recap.findings} value={count(step.findings)} />}
      </dl>
      <dl className="m-0 flex flex-col gap-1 border-t pt-3">
        {usage === null ? (
          <Row term={recap.tokens} value={recap.notMeasured} />
        ) : (
          <>
            <Row term={recap.input} value={count(usage.inputTokens)} />
            <Row term={recap.output} value={count(usage.outputTokens)} />
            <Row term={recap.cacheRead} value={count(usage.cacheReadTokens)} />
            <Row term={recap.cacheWrite} value={count(usage.cacheWriteTokens)} />
            <div title={messages.steps.tokensTitle}>
              <Row term={recap.weighted} value={count(weightedTokens(usage))} />
            </div>
          </>
        )}
      </dl>
    </div>
  );
}
