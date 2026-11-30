// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { useLayoutEffect, useRef, useState, type ReactElement } from 'react';
import { cn } from 'cn';
import { refusalOf, setBrickEnabled } from '@/lib/api-client';
import { useBricks } from '@/hooks/use-bricks';
import { useMessages } from '@/hooks/use-messages';
import { Switch } from '@/components/ui/switch';

interface BrickDescriptionProps {
  text: string;
  isExpanded: boolean;
  onToggle: () => void;
}

/** The description on two lines, with a button to read the rest only when there is a rest. */
function BrickDescription({ text, isExpanded, onToggle }: BrickDescriptionProps): ReactElement {
  const labels = useMessages().settings.bricks;
  const paragraph = useRef<HTMLParagraphElement>(null);
  const [isClamped, setIsClamped] = useState(false);

  useLayoutEffect(() => {
    const element = paragraph.current;
    if (element === null || isExpanded) return;
    const measure = (): void => setIsClamped(element.scrollHeight > element.clientHeight + 1);
    measure();
    if (typeof ResizeObserver !== 'function') return;
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, [text, isExpanded]);

  return (
    <>
      <p ref={paragraph} className={cn('m-0 text-xs text-muted-foreground', !isExpanded && 'line-clamp-2')}>
        {text}
      </p>
      {(isClamped || isExpanded) && (
        <button
          type="button"
          aria-expanded={isExpanded}
          onClick={onToggle}
          className="self-start text-xs font-medium text-subtle underline-offset-2 hover:text-foreground hover:underline"
        >
          {isExpanded ? labels.less : labels.more}
        </button>
      )}
    </>
  );
}

/** The bricks of the catalogue, each with the switch that puts it in or out of service. */
export function SettingsBricks(): ReactElement {
  const messages = useMessages();
  const text = messages.settings.bricks;
  const bricks = useBricks();
  /** The refusal of the last change, on the row of the brick it was about. */
  const [failure, setFailure] = useState<{ brickId: string; text: string } | null>(null);
  const [pendingId, setPendingId] = useState<string | null>(null);
  const [expandedId, setExpandedId] = useState<string | null>(null);
  const sorted = [...bricks].sort((left, right) => left.name.localeCompare(right.name, messages.locale));

  const toggle = (brickId: string, isEnabled: boolean): void => {
    // A second change while one runs is ignored, not disabled: the switch keeps the focus.
    if (pendingId !== null) return;
    setFailure(null);
    setPendingId(brickId);
    setBrickEnabled(brickId, isEnabled)
      // The snapshot the daemon sends after the change moves the switch.
      .catch((cause: unknown) => setFailure({ brickId, text: refusalOf(cause) ?? text.failed }))
      .finally(() => setPendingId(null));
  };

  return (
    <>
      <p className="m-0 border-b border-line px-6 py-3 text-xs text-muted-foreground">{text.hint}</p>
      <ul className="m-0 min-h-0 list-none divide-y divide-line overflow-y-auto px-6 pb-4 pt-0">
        {sorted.map((brick) => {
          const switchId = `brick-${brick.id}`;
          const errorId = `${switchId}-error`;
          const isExpanded = expandedId === brick.id;
          const error = failure?.brickId === brick.id ? failure.text : null;
          return (
            <li key={brick.id} className="flex items-start gap-4 py-3">
              <div className={cn('flex min-w-0 flex-1 flex-col gap-0.5', brick.isDisabled && 'opacity-60')}>
                <label htmlFor={switchId} className="flex flex-wrap items-baseline gap-x-2 text-[13px] font-medium">
                  {brick.name}
                  <span className="font-mono text-[11px] font-normal text-muted-foreground">{brick.id}</span>
                  {brick.effort !== null && (
                    <span className="rounded-[5px] bg-secondary px-1.5 py-px text-[11px] font-normal leading-4 text-subtle">{text.effort(brick.effort)}</span>
                  )}
                  {brick.isWatch && (
                    <span className="rounded-[5px] bg-secondary px-1.5 py-px text-[11px] font-normal leading-4 text-subtle">{text.runByAtlas}</span>
                  )}
                </label>
                <BrickDescription
                  text={brick.description}
                  isExpanded={isExpanded}
                  onToggle={() => setExpandedId(isExpanded ? null : brick.id)}
                />
                {error !== null && (
                  <p id={errorId} role="alert" className="m-0 mt-1 text-xs text-blocked-text">
                    {error}
                  </p>
                )}
              </div>
              <Switch
                id={switchId}
                checked={!brick.isDisabled}
                aria-busy={pendingId === brick.id || undefined}
                aria-describedby={error !== null ? errorId : undefined}
                onCheckedChange={(isChecked) => toggle(brick.id, isChecked)}
                className="mt-0.5 data-[state=unchecked]:bg-muted-foreground/45"
              />
            </li>
          );
        })}
      </ul>
    </>
  );
}
