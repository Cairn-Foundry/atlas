// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

export interface HistoryBrowse {
  /** Counted from the oldest message, so one arriving while browsing does not shift it. */
  index: number;
  /** What was in the field when browsing started. */
  draft: string;
  /** What browsing put in the field; any other text there means it is over. */
  recalled: string;
}

/** The message older than the one shown; null when there is none, or when the history was emptied under it. */
export function recallPrevious(
  history: readonly string[],
  browse: HistoryBrowse | null,
  currentText: string,
): { browse: HistoryBrowse; text: string } | null {
  if (browse !== null && browse.index >= history.length) return null;
  const index = (browse?.index ?? history.length) - 1;
  const text = history[index];
  if (text === undefined) return null;
  return { browse: { index, draft: browse?.draft ?? currentText, recalled: text }, text };
}

/** The message newer than the one shown, then the draft, which ends browsing; null when not browsing. */
export function recallNext(
  history: readonly string[],
  browse: HistoryBrowse | null,
): { browse: HistoryBrowse | null; text: string } | null {
  if (browse === null || browse.index >= history.length) return null;
  const index = browse.index + 1;
  const text = history[index];
  if (text === undefined) return { browse: null, text: browse.draft };
  return { browse: { ...browse, index, recalled: text }, text };
}
