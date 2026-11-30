// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useId, type ReactElement, type ReactNode } from 'react';
import type { Language } from '@/lib/contract';
import type { Messages } from '@/lib/messages/fr';
import { setLanguage } from '@/lib/api-client';
import { checkForUpdates, installPercent, installUpdate, type UpdateState } from '@/lib/update';
import { currentLanguage, messagesFor, showLanguage } from '@/lib/i18n';
import { applyTheme, type Theme } from '@/lib/theme';
import { useLanguage, useMessages } from '@/hooks/use-messages';
import { useTheme } from '@/hooks/use-theme';
import { useUpdate } from '@/hooks/use-update';
import { Button } from '@/components/ui/button';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { SEGMENT, SEGMENTS } from './segment-classes';

const LANGUAGES: readonly Language[] = ['fr', 'en'];
const THEMES: readonly Theme[] = ['light', 'dark'];

function chooseLanguage(language: Language): void {
  const previous = currentLanguage();
  showLanguage(language);
  // The daemon pushes its snapshot once it has the new language; if it refuses, the old one comes back.
  setLanguage(language).catch(() => showLanguage(previous));
}

interface SettingRowProps {
  label: string;
  hint: ReactNode;
  children: (labelId: string) => ReactNode;
}

/** A setting: its name and what it changes on the left, its control on the right. */
function SettingRow({ label, hint, children }: SettingRowProps): ReactElement {
  const labelId = useId();
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-6 gap-y-2 py-4">
      <div className="flex min-w-64 flex-1 flex-col gap-0.5">
        <span id={labelId} className="text-[13px] font-medium">
          {label}
        </span>
        <div className="text-xs text-muted-foreground">{hint}</div>
      </div>
      {children(labelId)}
    </div>
  );
}

/** Where the update stands, in words: the line under the name of the setting. */
function updateStatus(update: UpdateState, text: Messages['update'], locale: string): string {
  if (update.phase === 'disabled') return text.disabled;
  if (update.phase === 'checking') return text.checking;
  if (update.available !== null) {
    if (update.phase !== 'installing') return text.available(update.available.version);
    const percent = installPercent(update.progress);
    return percent === 100 ? text.restarting : text.downloading(percent);
  }
  if (update.checkedAt === null) return text.schedule;
  return text.upToDate(new Date(update.checkedAt).toLocaleTimeString(locale, { hour: '2-digit', minute: '2-digit' }));
}

function UpdateRow({ workingAgents }: { workingAgents: number }): ReactElement {
  const messages = useMessages();
  const text = messages.update;
  const update = useUpdate();
  const { available } = update;
  const canInstall = update.phase === 'available';
  return (
    <SettingRow
      label={text.label}
      hint={
        <div className="flex flex-col gap-1">
          <span>
            {updateStatus(update, text, messages.locale)}
            {available?.releasePage != null && (
              <>
                {' '}
                <a href={available.releasePage} target="_blank" rel="noreferrer" className="font-medium text-foreground underline underline-offset-2 hover:text-working">
                  {text.whatsNew}
                </a>
              </>
            )}
          </span>
          {canInstall && workingAgents > 0 && <span className="text-waiting-text">{text.agentsStopped(workingAgents)}</span>}
          {update.error !== null && (
            <span role="alert" className="whitespace-pre-wrap text-blocked-text">
              {update.error}
            </span>
          )}
        </div>
      }
    >
      {() =>
        update.phase === 'disabled' ? null : available !== null ? (
          <Button size="sm" disabled={!canInstall} onClick={() => void installUpdate()}>
            {text.install}
          </Button>
        ) : (
          <Button size="sm" variant="outline" disabled={update.phase === 'checking'} onClick={() => void checkForUpdates()}>
            {text.check}
          </Button>
        )
      }
    </SettingRow>
  );
}

interface SettingsGeneralProps {
  /** The version the daemon gave: null until it answers, undefined when it could not. */
  version: string | null | undefined;
  /** The agents an update would stop: the shell stops the daemon to install it. */
  workingAgents: number;
}

export function SettingsGeneral({ version, workingAgents }: SettingsGeneralProps): ReactElement {
  const text = useMessages().settings.general;
  const language = useLanguage();
  const theme = useTheme();
  return (
    <div className="flex flex-col divide-y divide-line px-6 py-2">
      <SettingRow label={text.language} hint={text.languageHint}>
        {(labelId) => (
          <ToggleGroup
            type="single"
            value={language}
            onValueChange={(value) => {
              // A click on the language in use would leave none picked: nothing changes.
              if (value === 'fr' || value === 'en') chooseLanguage(value);
            }}
            aria-labelledby={labelId}
            className={SEGMENTS}
          >
            {LANGUAGES.map((option) => (
              // Each language is named in its own words, so that the master finds his own.
              <ToggleGroupItem key={option} value={option} lang={option} className={SEGMENT}>
                {messagesFor(option).language.name}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        )}
      </SettingRow>
      <SettingRow label={text.theme} hint={text.themeHint}>
        {(labelId) => (
          <ToggleGroup
            type="single"
            value={theme}
            onValueChange={(value) => {
              if (value === 'light' || value === 'dark') applyTheme(value);
            }}
            aria-labelledby={labelId}
            className={SEGMENTS}
          >
            {THEMES.map((option) => (
              <ToggleGroupItem key={option} value={option} className={SEGMENT}>
                {text[option]}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        )}
      </SettingRow>
      <SettingRow label={text.version} hint={text.versionHint}>
        {() => (
          <span className="font-mono text-[13px] text-subtle">
            {version === undefined ? text.unknownVersion : version === null ? '...' : `Atlas ${version}`}
          </span>
        )}
      </SettingRow>
      <UpdateRow workingAgents={workingAgents} />
    </div>
  );
}
