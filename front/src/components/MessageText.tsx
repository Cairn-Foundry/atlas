// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import type { ReactNode } from 'react';
import { cn } from 'cn';
import type { AgentView, ProjectSummary } from '@/lib/contract';
import { splitMentions } from '@/lib/mentions';
import { useMessages } from '@/hooks/use-messages';

interface MessageTextProps {
  text: string;
  agents: readonly AgentView[];
  projects?: readonly ProjectSummary[] | undefined;
  onOpenAgent: (agentId: string) => void;
}

/**
 * Plain text where each known `@TICKET` becomes a chip that opens the agent's session, and each
 * known `@project` a chip that only names it: a project has no page to open.
 */
export function MessageText({ text, agents, projects, onOpenAgent }: MessageTextProps): ReactNode {
  const messages = useMessages();
  return splitMentions(text, agents, projects).map((segment, index) => {
    switch (segment.type) {
      case 'text':
        return segment.value;
      case 'mention':
        return (
          <button
            key={index}
            type="button"
            title={messages.message.openSessionOf(segment.agent.ticketRef)}
            onClick={() => onOpenAgent(segment.agent.id)}
            className={cn(CHIP_LOOK, 'hover:bg-background')}
          >
            {segment.value}
          </button>
        );
      case 'project':
        return (
          <span key={index} title={messages.message.projectMention(segment.project.name)} className={CHIP_LOOK}>
            {segment.value}
          </span>
        );
    }
  });
}

const CHIP_LOOK = 'rounded-[5px] bg-background/70 px-1 font-mono text-[13px] text-foreground ring-1 ring-border';
