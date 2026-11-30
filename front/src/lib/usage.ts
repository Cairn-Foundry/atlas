// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { StepUsage } from '@/lib/contract';

/** The periods the usage report covers, in days; null is all time. */
export const USAGE_PERIODS = [7, 30, 90, null] as const;

export type UsagePeriod = (typeof USAGE_PERIODS)[number];

/** The kinds of tokens, in the order they are shown. */
export const TOKEN_KINDS = ['inputTokens', 'outputTokens', 'cacheReadTokens', 'cacheWriteTokens'] as const;

/** Every token counted at face value, as the daemon ranks them: no price weighs one kind against another. */
export function totalTokens(usage: StepUsage): number {
  return TOKEN_KINDS.reduce((sum, kind) => sum + usage[kind], 0);
}

const numberFormatsByLocale = new Map<string, Intl.NumberFormat>();

/** A count written out in full, the way the language groups its digits. */
export function formatCount(count: number, locale: string): string {
  let format = numberFormatsByLocale.get(locale);
  if (format === undefined) {
    format = new Intl.NumberFormat(locale);
    numberFormatsByLocale.set(locale, format);
  }
  return format.format(count);
}

/** The width of a bar in percent of the largest one; what is not zero stays visible. */
export function barPercent(value: number, largest: number): number {
  if (value <= 0 || largest <= 0) return 0;
  return Math.max(1, Math.round((value / largest) * 100));
}

const dayFormatsByLocale = new Map<string, Intl.DateTimeFormat>();

/** A day of the report ("2026-11-03") the way the language writes it; the key itself when unreadable. */
export function formatUsageDay(key: string, locale: string): string {
  // Without a time, the date would be read as UTC and could show as the day before.
  const day = new Date(`${key}T00:00:00`);
  if (Number.isNaN(day.getTime())) return key;
  let format = dayFormatsByLocale.get(locale);
  if (format === undefined) {
    format = new Intl.DateTimeFormat(locale, { day: 'numeric', month: 'short', year: 'numeric' });
    dayFormatsByLocale.set(locale, format);
  }
  return format.format(day);
}
