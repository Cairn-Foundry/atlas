// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useRef, useState, type ReactElement } from 'react';
import type { AgentView, ProjectSummary, ToolView } from '@/lib/contract';
import { fetchTools, fetchVersion } from '@/lib/api-client';
import { useMediaQuery } from '@/hooks/use-media-query';
import { useMessages } from '@/hooks/use-messages';
import { useUpdate } from '@/hooks/use-update';
import { Dialog, DialogClose, DialogContent, DialogDescription, DialogHeader, DialogTitle, DialogTrigger } from '@/components/ui/dialog';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { SettingsBricks } from './SettingsBricks';
import { SettingsGeneral } from './SettingsGeneral';
import { SettingsMemory } from './SettingsMemory';
import { SettingsProjects } from './SettingsProjects';
import { SettingsTools, type ToolsCheck } from './SettingsTools';
import { SettingsUsage } from './SettingsUsage';
import { StrokeIcon } from './StrokeIcon';
import { UpdateBanner } from './UpdateBanner';

type SettingsTab = 'general' | 'projects' | 'memory' | 'bricks' | 'tools' | 'usage';
const TABS: readonly SettingsTab[] = ['general', 'projects', 'memory', 'bricks', 'tools', 'usage'];

interface SettingsDialogProps {
  agents: readonly AgentView[];
  projects: readonly ProjectSummary[];
}

/** The settings of the factory, opened from the header: language and theme, projects, memory, bricks in service, tools of the machine, usage. */
export function SettingsDialog({ agents, projects }: SettingsDialogProps): ReactElement {
  const messages = useMessages();
  const update = useUpdate();
  const text = messages.settings;
  // The tabs stand on the left once there is room for them, above the content on a narrow window.
  const isWide = useMediaQuery('(min-width: 640px)');
  const [tab, setTab] = useState<SettingsTab>('general');
  /** The version the daemon gave; null until it answers, undefined when it could not. */
  const [version, setVersion] = useState<string | null | undefined>(null);
  const [check, setCheck] = useState<ToolsCheck>({ state: 'checking', tools: null });
  /** Only the answer of the last check counts: an earlier one that comes back late is dropped. */
  const lastCheck = useRef(0);

  const checkTools = (): void => {
    const id = ++lastCheck.current;
    setCheck((previous) => ({ state: 'checking', tools: previous.tools }));
    fetchTools()
      .then((tools: ToolView[]) => {
        if (id === lastCheck.current) setCheck({ state: 'done', tools });
      })
      .catch(() => {
        if (id === lastCheck.current) setCheck((previous) => ({ state: 'failed', tools: previous.tools }));
      });
  };

  const open = (): void => {
    fetchVersion()
      .then(setVersion)
      .catch(() => setVersion(undefined));
    checkTools();
  };

  return (
    <Dialog
      onOpenChange={(isOpen) => {
        if (isOpen) open();
        else setTab('general');
      }}
    >
      <DialogTrigger asChild>
        <button
          type="button"
          aria-label={text.open}
          title={text.open}
          className="flex size-10 flex-none items-center justify-center rounded-full text-subtle transition-colors hover:bg-secondary hover:text-foreground"
        >
          <StrokeIcon size={14} strokeWidth={1.4} strokeLinecap="round">
            <path d="M2 4h6M11 4h1M2 10h1M6 10h6" />
            <circle cx="9.5" cy="4" r="1.5" />
            <circle cx="4.5" cy="10" r="1.5" />
          </StrokeIcon>
        </button>
      </DialogTrigger>
      {/* A new version opens the settings too: it is installed from the general tab. */}
      {update.available !== null && (
        <DialogTrigger asChild>
          <UpdateBanner update={update} available={update.available} />
        </DialogTrigger>
      )}
      {/* The close button of the dialog is drawn here: the one shadcn ships only speaks English. */}
      <DialogContent showCloseButton={false} className="flex h-[min(600px,85dvh)] flex-col gap-0 overflow-hidden p-0 sm:max-w-[760px]">
        <DialogHeader className="flex-row items-center justify-between gap-4 space-y-0 border-b border-line py-3 pl-6 pr-3 text-left">
          <DialogTitle>{text.title}</DialogTitle>
          <DialogDescription className="sr-only">{text.description}</DialogDescription>
          <DialogClose
            aria-label={text.close}
            className="flex size-9 flex-none items-center justify-center rounded-full text-subtle transition-colors hover:bg-secondary hover:text-foreground"
          >
            <StrokeIcon size={14} strokeWidth={1.4} strokeLinecap="round">
              <path d="M3.5 3.5l7 7M10.5 3.5l-7 7" />
            </StrokeIcon>
          </DialogClose>
        </DialogHeader>
        <Tabs
          value={tab}
          onValueChange={(value) => setTab(value as SettingsTab)}
          orientation={isWide ? 'vertical' : 'horizontal'}
          className="min-h-0 flex-1 gap-0"
        >
          <div className="flex-none border-b border-line bg-secondary/50 p-2 sm:w-44 sm:border-b-0 sm:border-r sm:p-3">
            <TabsList aria-label={text.sections} className="w-full gap-0.5 bg-transparent p-0">
              {TABS.map((value) => (
                <TabsTrigger key={value} value={value} className="h-8 px-3 text-[13px] sm:flex-none">
                  {text.tabs[value]}
                </TabsTrigger>
              ))}
            </TabsList>
          </div>
          <TabsContent value="general" className="min-h-0 overflow-y-auto">
            <SettingsGeneral version={version} workingAgents={agents.filter((agent) => agent.status === 'working').length} />
          </TabsContent>
          <TabsContent value="projects" className="min-h-0 overflow-y-auto">
            <SettingsProjects projects={projects} agents={agents} />
          </TabsContent>
          <TabsContent value="memory" className="min-h-0 overflow-y-auto">
            <SettingsMemory />
          </TabsContent>
          <TabsContent value="bricks" className="flex min-h-0 flex-col">
            <SettingsBricks />
          </TabsContent>
          <TabsContent value="tools" className="min-h-0 overflow-y-auto">
            <SettingsTools check={check} onCheck={checkTools} />
          </TabsContent>
          <TabsContent value="usage" className="min-h-0 overflow-y-auto">
            <SettingsUsage />
          </TabsContent>
        </Tabs>
      </DialogContent>
    </Dialog>
  );
}
