// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { Children, createContext, useContext, useMemo, type ReactElement, type ReactNode } from 'react';
import Markdown, { type Components } from 'react-markdown';
import remarkGfm from 'remark-gfm';
import type { AgentView, ProjectSummary } from '@/lib/contract';
import { useMessages } from '@/hooks/use-messages';
import { MessageText } from './MessageText';

interface MarkdownMessageProps {
  text: string;
  agents: readonly AgentView[];
  projects?: readonly ProjectSummary[] | undefined;
  onOpenAgent: (agentId: string) => void;
}

/**
 * The orchestrator answers in Markdown. Rendered without raw HTML; `@TICKET` and `@project` mentions
 * in the text stay chips (code spans and blocks are left untouched).
 */
export function MarkdownMessage({ text, agents, projects, onOpenAgent }: MarkdownMessageProps): ReactElement {
  const mentionable = useMemo(() => ({ agents, projects, onOpenAgent }), [agents, projects, onOpenAgent]);
  return (
    <div className="atlas-markdown select-text">
      <Mentionables value={mentionable}>
        <Markdown remarkPlugins={REMARK_PLUGINS} skipHtml components={COMPONENTS}>
          {text}
        </Markdown>
      </Mentionables>
    </div>
  );
}

const REMARK_PLUGINS = [remarkGfm];

const Mentionables = createContext<Omit<MarkdownMessageProps, 'text'>>({
  agents: [],
  onOpenAgent: () => undefined,
});

function Mentions({ children }: { children: ReactNode }): ReactNode {
  const { agents, projects, onOpenAgent } = useContext(Mentionables);
  return Children.map(children, (child) =>
    typeof child === 'string' ? (
      <MessageText text={child} agents={agents} projects={projects} onOpenAgent={onOpenAgent} />
    ) : (
      child
    ),
  );
}

/**
 * Defined once, outside the render: components rebuilt at each render are new element types, and
 * React would remount the whole message at every event of the factory, dropping the selection and
 * the focus. The agents and projects reach the mentions through a context instead.
 */
const COMPONENTS: Components = {
  p: ({ children }) => (
    <p>
      <Mentions>{children}</Mentions>
    </p>
  ),
  li: ({ children }) => (
    <li>
      <Mentions>{children}</Mentions>
    </li>
  ),
  strong: ({ children }) => (
    <strong>
      <Mentions>{children}</Mentions>
    </strong>
  ),
  em: ({ children }) => (
    <em>
      <Mentions>{children}</Mentions>
    </em>
  ),
  // The table scrolls inside its own frame: squeezed into the width of the pane, its columns
  // would break their words one letter per line.
  table: ({ children }) => <ScrollableTable>{children}</ScrollableTable>,
  td: ({ children }) => (
    <td>
      <Mentions>{children}</Mentions>
    </td>
  ),
  th: ({ children }) => (
    <th>
      <Mentions>{children}</Mentions>
    </th>
  ),
  h1: ({ children }) => (
    <h3>
      <Mentions>{children}</Mentions>
    </h3>
  ),
  h2: ({ children }) => (
    <h3>
      <Mentions>{children}</Mentions>
    </h3>
  ),
  h3: ({ children }) => (
    <h3>
      <Mentions>{children}</Mentions>
    </h3>
  ),
  a: ({ href, children }) =>
    isExternalLink(href) ? (
      <a href={href} target="_blank" rel="noopener noreferrer">
        {children}
      </a>
    ) : (
      <span>{children}</span>
    ),
};

/** Focusable, so a keyboard reaches the columns past the edge: WebKit does not focus a scroller by itself. */
function ScrollableTable({ children }: { children: ReactNode }): ReactElement {
  const messages = useMessages();
  return (
    <div className="atlas-markdown-table" role="region" aria-label={messages.markdown.table} tabIndex={0}>
      <table>{children}</table>
    </div>
  );
}

const EXTERNAL_PROTOCOLS = new Set(['http:', 'https:', 'mailto:']);

/**
 * A relative link resolves against the page, which is the application itself (`http://tauri.localhost/...`
 * on Windows): opened in a new window it shows a second Atlas, so only links that leave it stay links.
 */
function isExternalLink(href: string | undefined): href is string {
  if (href === undefined) return false;
  try {
    return EXTERNAL_PROTOCOLS.has(new URL(href).protocol);
  } catch {
    return false;
  }
}
