// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useEffect, useId, useRef, useState, type FormEvent, type KeyboardEvent, type ReactElement } from 'react';
import type { AgentView, ProjectSummary } from '@/lib/contract';
import { cn } from 'cn';
import { refusalOf, sendOrchestratorMessage, stopOrchestratorRun } from '@/lib/api-client';
import { mentionedAgentIds, mentionedProjectNames, type MentionTarget } from '@/lib/mentions';
import { isCaretOnFirstLine, isCaretOnLastLine } from '@/lib/caret-line';
import { recallNext, recallPrevious, type HistoryBrowse } from '@/lib/message-history';
import { useMentionCombobox } from '@/hooks/use-mention-combobox';
import { useMessages } from '@/hooks/use-messages';
import { Textarea } from '@/components/ui/textarea';
import { StrokeIcon } from './StrokeIcon';

const IME_KEY_CODE = 229;
const ACTION_BUTTON_CLASS =
  'flex size-11 items-center justify-center rounded-full bg-primary text-primary-foreground transition-opacity disabled:opacity-30';

interface ComposerProps {
  agents: readonly AgentView[];
  projects: readonly ProjectSummary[];
  /** The messages already sent, oldest first, that the arrows bring back. */
  sentTexts: readonly string[];
  /** The orchestrator's run the master may stop. */
  stoppableRunId?: string | null | undefined;
  /** A withdrawn message to put back in the field, if nothing is typed; a new object each time. */
  recalled?: { text: string } | undefined;
}

function MentionOption({ target }: { target: MentionTarget }): ReactElement {
  const [name, detail] =
    target.kind === 'agent'
      ? [target.agent.ticketRef, target.agent.title !== target.agent.ticketRef ? target.agent.title : null]
      : [target.project.name, target.project.path];
  return (
    <>
      <span className="font-mono text-xs">{name}</span>
      {detail !== null && <span className="truncate text-muted-foreground">{detail}</span>}
    </>
  );
}

export function Composer({ agents, projects, sentTexts, stoppableRunId = null, recalled }: ComposerProps): ReactElement {
  const messages = useMessages();
  const textareaId = useId();
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const combobox = useMentionCombobox(agents, projects, textareaRef);
  const { text, suggestions, isListOpen, highlightedIndex, listboxId, optionId } = combobox;
  const [isBroadcast, setIsBroadcast] = useState(false);
  const [isSending, setIsSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [browse, setBrowse] = useState<HistoryBrowse | null>(null);
  const canSend = text.trim() !== '' && !isSending;
  const stoppedRunId = text.trim() === '' ? stoppableRunId : null;
  const groups = (
    [
      { kind: 'agent', label: messages.composer.agentsGroupLabel },
      { kind: 'project', label: messages.composer.projectsGroupLabel },
    ] as const
  )
    .map((group) => ({ ...group, options: suggestions.flatMap((target, index) => (target.kind === group.kind ? [{ target, index }] : [])) }))
    .filter((group) => group.options.length > 0);

  // Two full groups are taller than the list: the highlighted option stays in sight.
  const activeOptionId = isListOpen ? optionId(highlightedIndex) : undefined;
  useEffect(() => {
    // Not in every DOM: jsdom has no layout, hence no scrollIntoView.
    if (activeOptionId !== undefined) document.getElementById(activeOptionId)?.scrollIntoView?.({ block: 'nearest' });
  }, [activeOptionId]);

  const handledRecall = useRef(recalled);
  useEffect(() => {
    if (recalled === handledRecall.current) return;
    handledRecall.current = recalled;
    if (recalled !== undefined && textareaRef.current?.value.trim() === '') combobox.recall(recalled.text);
  });

  const stop = async (runId: string): Promise<void> => {
    setError(null);
    try {
      setError(await stopOrchestratorRun(runId));
    } catch {
      setError(messages.composer.stopFailed);
    }
  };

  const send = async (): Promise<void> => {
    if (!canSend) return;
    setIsSending(true);
    setError(null);
    try {
      const message = text.trim();
      await sendOrchestratorMessage({ text: message, broadcast: isBroadcast, mentions: mentionedAgentIds(message, agents), projects: mentionedProjectNames(message, agents, projects) });
      // What was typed while the message was leaving stays in the field.
      if (textareaRef.current?.value.trim() === message) combobox.clear();
      setBrowse(null);
      setIsBroadcast(false);
    } catch (cause) {
      const refusal = refusalOf(cause);
      setError(refusal === null ? messages.composer.sendFailed : messages.composer.sendRefused(refusal));
    } finally {
      setIsSending(false);
    }
  };

  const handleSubmit = (event: FormEvent<HTMLFormElement>): void => {
    event.preventDefault();
    void send();
  };

  /** Shell-like history on the arrows; true when the key was used for that. */
  const handleHistoryKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>): boolean => {
    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return false;
    if (event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return false;
    const textarea = event.currentTarget;
    if (textarea.selectionStart !== textarea.selectionEnd) return false;
    const isUp = event.key === 'ArrowUp';
    if (!(isUp ? isCaretOnFirstLine(textarea) : isCaretOnLastLine(textarea))) return false;
    // An edit, a picked mention or a cleared field all end browsing: the text is no longer the recalled one.
    const activeBrowse = browse?.recalled === text ? browse : null;
    const result = isUp ? recallPrevious(sentTexts, activeBrowse, text) : recallNext(sentTexts, activeBrowse);
    if (result === null) return false;
    event.preventDefault();
    combobox.recall(result.text);
    setBrowse(result.browse);
    return true;
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>): void => {
    // A key that serves an input method (it commits a composition) is not ours: WebKit reports the
    // committing Enter as not composing, and only its key code 229 tells.
    if (event.nativeEvent.isComposing || event.keyCode === IME_KEY_CODE) return;
    if (combobox.handleListKeyDown(event)) return;
    if (handleHistoryKeyDown(event)) return;
    if (event.key === 'Enter' && !event.shiftKey) {
      event.preventDefault();
      void send();
    }
  };

  return (
    <form onSubmit={handleSubmit} className="relative flex-none px-4 pb-5 pt-3">
      {isListOpen && (
        <div
          id={listboxId}
          role="listbox"
          aria-label={messages.composer.mentionListLabel}
          className="absolute inset-x-4 bottom-full z-10 flex max-h-[min(320px,40vh)] flex-col gap-1.5 overflow-y-auto rounded-[14px] border bg-popover p-1.5 shadow-[0_8px_24px_-12px_rgba(16,18,23,0.25)]"
        >
          {groups.map((group) => (
            <div key={group.kind} role="group" aria-labelledby={`${listboxId}-${group.kind}`} className="flex flex-col gap-0.5">
              <div id={`${listboxId}-${group.kind}`} role="presentation" className="px-2.5 pt-1 text-xs font-medium text-subtle">
                {group.label}
              </div>
              {group.options.map(({ target, index }) => (
                <div
                  key={index}
                  id={optionId(index)}
                  role="option"
                  aria-selected={index === highlightedIndex}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => combobox.pick(target)}
                  onMouseEnter={() => combobox.highlight(index)}
                  className={cn(
                    'flex min-h-10 flex-none items-center gap-2.5 rounded-[10px] px-2.5 text-[13px]',
                    index === highlightedIndex && 'bg-secondary',
                  )}
                >
                  <MentionOption target={target} />
                </div>
              ))}
            </div>
          ))}
        </div>
      )}
      <div className="flex flex-col gap-1 rounded-[18px] border bg-background py-3 pl-3.5 pr-3 focus-within:outline-2 focus-within:outline-offset-2 focus-within:outline-ring">
        <label htmlFor={textareaId} className="sr-only">
          {messages.composer.messageLabel}
        </label>
        <Textarea
          ref={textareaRef}
          id={textareaId}
          rows={2}
          value={text}
          role="combobox"
          aria-autocomplete="list"
          aria-expanded={isListOpen}
          aria-controls={isListOpen ? listboxId : undefined}
          aria-activedescendant={isListOpen ? optionId(highlightedIndex) : undefined}
          onChange={combobox.handleChange}
          onSelect={combobox.handleSelect}
          onKeyDown={handleKeyDown}
          onBlur={combobox.handleBlur}
          onFocus={combobox.handleFocus}
          placeholder={isBroadcast ? messages.composer.broadcastPlaceholder : messages.composer.placeholder}
          className="max-h-[40vh] min-h-0 resize-none overflow-y-auto [overflow-wrap:anywhere] border-0 p-0 text-sm dark:bg-transparent leading-[21px] shadow-none focus-visible:outline-none focus-visible:ring-0"
        />
        <div className="flex items-center justify-between gap-2">
          <button
            type="button"
            aria-pressed={isBroadcast}
            onClick={() => setIsBroadcast((current) => !current)}
            className={cn(
              'flex h-11 items-center gap-1.5 rounded-[10px] px-2.5 text-[13px] transition-colors',
              isBroadcast ? 'bg-secondary text-foreground' : 'text-muted-foreground hover:bg-secondary',
            )}
          >
            <StrokeIcon size={16} strokeWidth={1.3}>
              <circle cx="8" cy="8" r="1.5" />
              <path d="M4.5 4.5a5 5 0 000 7M11.5 4.5a5 5 0 010 7M2.5 2.5a8 8 0 000 11M13.5 2.5a8 8 0 010 11" />
            </StrokeIcon>
            {messages.composer.broadcast}
          </button>
          {/* Two keys, two elements: a click on one never carries over to the other taking its place. */}
          {stoppedRunId !== null ? (
            <button
              key="stop"
              type="button"
              aria-label={messages.composer.stop}
              title={messages.composer.stop}
              // The second click of a double click on Send lands here once the field empties.
              onClick={(event) => {
                if (event.detail <= 1) void stop(stoppedRunId);
              }}
              className={ACTION_BUTTON_CLASS}
            >
              <StrokeIcon size={16} strokeWidth={1.6}>
                <path d="M4.5 4.5h7v7h-7z" fill="currentColor" />
              </StrokeIcon>
            </button>
          ) : (
            <button key="send" type="submit" aria-label={messages.composer.send} disabled={!canSend} className={ACTION_BUTTON_CLASS}>
              <StrokeIcon size={16} strokeWidth={1.6}>
                <path d="M8 13V3M3.5 7.5L8 3l4.5 4.5" />
              </StrokeIcon>
            </button>
          )}
        </div>
      </div>
      {error !== null && (
        <p role="alert" className="m-0 mt-2 text-xs text-blocked-text">
          {error}
        </p>
      )}
    </form>
  );
}
