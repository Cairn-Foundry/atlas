// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, describe, expect, it, vi } from 'vitest';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import type { ChatMessage } from '@/lib/contract';
import { makeAgent } from '@/test/fixtures';
import { Composer } from './Composer';
import { OrchestratorPanel } from './OrchestratorPanel';

const sendOrchestratorMessage = vi.fn(async () => {});
const stopOrchestratorRun = vi.fn(async (_runId: string): Promise<string | null> => null);
const withdrawMessage = vi.fn(async (_messageId: string): Promise<string | null> => null);
vi.mock('@/lib/api-client', () => ({
  refusalOf: () => null,
  resetOrchestrator: async () => null,
  sendOrchestratorMessage: (...args: unknown[]) => sendOrchestratorMessage(...(args as [])),
  stopOrchestratorRun: (runId: string) => stopOrchestratorRun(runId),
  withdrawMessage: (messageId: string) => withdrawMessage(messageId),
}));

const agents = [
  makeAgent({ id: 'a1', ticketRef: 'TOY-1', title: 'Ajouter une ligne' }),
  makeAgent({ id: 'a2', ticketRef: 'TOY-2', title: 'Ajouter NOTES.md' }),
];

afterEach(() => {
  cleanup();
  sendOrchestratorMessage.mockClear();
  stopOrchestratorRun.mockClear();
  withdrawMessage.mockReset();
  withdrawMessage.mockResolvedValue(null);
});

function type(textarea: HTMLTextAreaElement, value: string): void {
  fireEvent.change(textarea, { target: { value, selectionStart: value.length, selectionEnd: value.length } });
  // The key released after typing: without it React reports the selection late, on the next key.
  fireEvent.keyUp(textarea);
}

describe('Composer while the orchestrator works', () => {
  it('stays open and sends the next message once the daemon has accepted the previous one', async () => {
    render(<OrchestratorPanel messages={[]} agents={[]} projects={[]} isBusy queuedMessageIds={[]} stoppableRunId={null} now={0} onOpenAgent={() => {}} />);
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    const button = screen.getByRole('button', { name: 'Envoyer' }) as HTMLButtonElement;
    type(textarea, 'Lance PROJ-1');
    fireEvent.click(button);
    // The field empties once the daemon has answered.
    await vi.waitFor(() => expect(textarea.value).toBe(''));

    expect(textarea.disabled).toBe(false);
    type(textarea, 'Puis PROJ-2');
    await vi.waitFor(() => expect(button.disabled).toBe(false));
    fireEvent.click(button);
    await vi.waitFor(() =>
      expect(sendOrchestratorMessage).toHaveBeenLastCalledWith({ text: 'Puis PROJ-2', broadcast: false, mentions: [], projects: [] }),
    );
    expect(sendOrchestratorMessage).toHaveBeenCalledTimes(2);
  });
});

describe('Composer stop button', () => {
  const composer = (stoppableRunId: string | null) => <Composer agents={agents} projects={[]} sentTexts={[]} stoppableRunId={stoppableRunId} />;

  it('offers Stop while the field is empty, Send as soon as a text is typed', () => {
    render(composer('r1'));
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    expect(screen.queryByRole('button', { name: 'Envoyer' })).toBeNull();
    type(textarea, 'Puis PROJ-2');
    expect(screen.queryByRole('button', { name: 'Arrêter' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Envoyer' })).toBeTruthy();
    type(textarea, '  ');
    fireEvent.click(screen.getByRole('button', { name: 'Arrêter' }));
    expect(stopOrchestratorRun).toHaveBeenCalledWith('r1');
    expect(sendOrchestratorMessage).not.toHaveBeenCalled();
  });

  it('sends with Enter during a stoppable run, without stopping it', async () => {
    render(composer('r1'));
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    fireEvent.keyDown(textarea, { key: 'Enter' });
    type(textarea, 'Puis PROJ-2');
    fireEvent.keyDown(textarea, { key: 'Enter' });
    await vi.waitFor(() => expect(sendOrchestratorMessage).toHaveBeenCalledTimes(1));
    expect(stopOrchestratorRun).not.toHaveBeenCalled();
  });

  it('ignores the second click of a double click that lands on Stop', () => {
    render(composer('r1'));
    fireEvent.click(screen.getByRole('button', { name: 'Arrêter' }), { detail: 2 });
    expect(stopOrchestratorRun).not.toHaveBeenCalled();
  });

  it('shows why the daemon refused to stop', async () => {
    stopOrchestratorRun.mockResolvedValueOnce('cette requête est déjà terminée');
    render(composer('r1'));
    fireEvent.click(screen.getByRole('button', { name: 'Arrêter' }));
    expect((await screen.findByRole('alert')).textContent).toBe('cette requête est déjà terminée');
  });

  it('says that the request could not be stopped when the daemon cannot be reached', async () => {
    stopOrchestratorRun.mockRejectedValueOnce(new Error('offline'));
    render(composer('r1'));
    fireEvent.click(screen.getByRole('button', { name: 'Arrêter' }));
    expect((await screen.findByRole('alert')).textContent).toBe("Impossible d'arrêter la requête.");
  });

  it('offers the Stop of the panel for the run the daemon names', () => {
    render(<OrchestratorPanel messages={[]} agents={[]} projects={[]} isBusy queuedMessageIds={[]} stoppableRunId="r7" now={0} onOpenAgent={() => {}} />);
    fireEvent.click(screen.getByRole('button', { name: 'Arrêter' }));
    expect(stopOrchestratorRun).toHaveBeenCalledWith('r7');
  });

  it('offers no Stop when the orchestrator is busy with nothing stoppable, such as a validation', () => {
    render(<OrchestratorPanel messages={[]} agents={[]} projects={[]} isBusy queuedMessageIds={[]} stoppableRunId={null} now={0} onOpenAgent={() => {}} />);
    expect(screen.queryByRole('button', { name: 'Arrêter' })).toBeNull();
    expect(screen.getByRole('button', { name: 'Envoyer' })).toBeTruthy();
  });
});

describe('Withdrawing a queued message', () => {
  const queued: ChatMessage = { id: 'm2', role: 'user', text: 'Puis PROJ-2', agentId: null, kind: 'text', card: null, actions: [], createdAt: '2026-11-23T00:15:00.000Z' };
  const panel = (
    <OrchestratorPanel messages={[queued]} agents={[]} projects={[]} isBusy queuedMessageIds={['m2']} stoppableRunId="r1" now={0} onOpenAgent={() => {}} />
  );

  it('puts its text back in an empty field', async () => {
    render(panel);
    fireEvent.click(screen.getByRole('button', { name: 'Retirer' }));
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    await vi.waitFor(() => expect(textarea.value).toBe('Puis PROJ-2'));
    expect(withdrawMessage).toHaveBeenCalledWith('m2');
  });

  it('leaves what is being typed alone', async () => {
    render(panel);
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    type(textarea, 'Brouillon');
    // Waits for the daemon's answer and what it renders.
    await act(async () => {
      fireEvent.click(screen.getByRole('button', { name: 'Retirer' }));
    });
    expect(withdrawMessage).toHaveBeenCalled();
    expect(textarea.value).toBe('Brouillon');
    // Emptied later, the field does not get the withdrawn text back.
    type(textarea, '');
    expect(textarea.value).toBe('');
  });

  it('says that the message could not be withdrawn when the daemon cannot be reached', async () => {
    withdrawMessage.mockRejectedValueOnce(new Error('offline'));
    render(panel);
    fireEvent.click(screen.getByRole('button', { name: 'Retirer' }));
    await screen.findByText('Impossible de retirer ce message.');
    expect((screen.getByRole('combobox') as HTMLTextAreaElement).value).toBe('');
  });

  it('recalls the same text each time it is withdrawn again', async () => {
    render(panel);
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    fireEvent.click(screen.getByRole('button', { name: 'Retirer' }));
    await vi.waitFor(() => expect(textarea.value).toBe('Puis PROJ-2'));
    type(textarea, '');
    fireEvent.click(screen.getByRole('button', { name: 'Retirer' }));
    await vi.waitFor(() => expect(textarea.value).toBe('Puis PROJ-2'));
  });

  it('says why a message could not be withdrawn and recalls nothing', async () => {
    withdrawMessage.mockResolvedValueOnce('ce message ne patiente plus');
    render(panel);
    fireEvent.click(screen.getByRole('button', { name: 'Retirer' }));
    await screen.findByText('ce message ne patiente plus');
    expect((screen.getByRole('combobox') as HTMLTextAreaElement).value).toBe('');
  });
});

describe('Composer mentions', () => {
  it('suggests agents after @ and inserts the picked one with the keyboard', () => {
    render(<Composer agents={agents} projects={[]} sentTexts={[]} />);
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    type(textarea, 'Relance @TO');
    expect(textarea.getAttribute('aria-expanded')).toBe('true');
    expect(screen.getAllByRole('option').map((option) => option.textContent)).toEqual(['TOY-1Ajouter une ligne', 'TOY-2Ajouter NOTES.md']);

    fireEvent.keyDown(textarea, { key: 'ArrowDown' });
    expect(screen.getAllByRole('option')[1]?.getAttribute('aria-selected')).toBe('true');
    fireEvent.keyDown(textarea, { key: 'Enter' });
    expect(textarea.value).toBe('Relance @TOY-2 ');
    expect(screen.queryByRole('listbox')).toBeNull();
    expect(sendOrchestratorMessage).not.toHaveBeenCalled();
  });

  it('closes the list on Escape and sends the mentioned agent ids', async () => {
    render(<Composer agents={agents} projects={[]} sentTexts={[]} />);
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    type(textarea, '@TOY-1 et @TO');
    fireEvent.keyDown(textarea, { key: 'Escape' });
    expect(screen.queryByRole('listbox')).toBeNull();
    fireEvent.keyDown(textarea, { key: 'Enter' });
    await vi.waitFor(() =>
      expect(sendOrchestratorMessage).toHaveBeenCalledWith({ text: '@TOY-1 et @TO', broadcast: false, mentions: ['a1'], projects: [] }),
    );
  });
});

describe('Composer history', () => {
  function renderComposer(sentTexts: readonly string[]) {
    const view = render(<Composer agents={agents} projects={[]} sentTexts={sentTexts} />);
    return { ...view, textarea: screen.getByRole('combobox') as HTMLTextAreaElement };
  }

  /** False when the composer took the key, true when the field keeps its native behaviour. */
  function press(textarea: HTMLTextAreaElement, key: 'ArrowUp' | 'ArrowDown', init: KeyboardEventInit = {}): boolean {
    return fireEvent.keyDown(textarea, { key, ...init });
  }

  it('recalls the sent messages with ArrowUp, newest first, caret at the end', () => {
    const { textarea } = renderComposer(['one', 'two']);
    expect(press(textarea, 'ArrowUp')).toBe(false);
    expect(textarea.value).toBe('two');
    textarea.setSelectionRange(0, 0);
    press(textarea, 'ArrowUp');
    expect(textarea.value).toBe('one');
    expect([textarea.selectionStart, textarea.selectionEnd]).toEqual([3, 3]);
    expect(press(textarea, 'ArrowUp')).toBe(true);
    expect(textarea.value).toBe('one');
  });

  it('moves the caret to the end even when the recalled text is the one already shown', () => {
    const { textarea } = renderComposer(['same', 'same']);
    press(textarea, 'ArrowUp');
    textarea.setSelectionRange(0, 0);
    press(textarea, 'ArrowUp');
    expect([textarea.selectionStart, textarea.selectionEnd]).toEqual([4, 4]);
  });

  it('keeps the native arrows with nothing sent yet', () => {
    const { textarea } = renderComposer([]);
    type(textarea, 'draft');
    expect(press(textarea, 'ArrowUp')).toBe(true);
    expect(press(textarea, 'ArrowDown')).toBe(true);
    expect(textarea.value).toBe('draft');
  });

  it('comes back with ArrowDown to the newer message, then to the draft', () => {
    const { textarea } = renderComposer(['one', 'two']);
    type(textarea, 'draft');
    press(textarea, 'ArrowUp');
    press(textarea, 'ArrowUp');
    press(textarea, 'ArrowDown');
    expect(textarea.value).toBe('two');
    press(textarea, 'ArrowDown');
    expect(textarea.value).toBe('draft');
    expect(press(textarea, 'ArrowDown')).toBe(true);
    expect(textarea.value).toBe('draft');
  });

  it('restores an empty draft', () => {
    const { textarea } = renderComposer(['one']);
    press(textarea, 'ArrowUp');
    press(textarea, 'ArrowDown');
    expect(textarea.value).toBe('');
  });

  it('leaves the arrows to the caret off the first and last lines', () => {
    const { textarea } = renderComposer(['one']);
    type(textarea, 'a\nb\nc');
    textarea.setSelectionRange(2, 2);
    expect(press(textarea, 'ArrowUp')).toBe(true);
    expect(press(textarea, 'ArrowDown')).toBe(true);
    expect(textarea.value).toBe('a\nb\nc');
  });

  it('changes message only from the first line going up, and from the last going down', () => {
    const { textarea } = renderComposer(['old', 'a\nb']);
    press(textarea, 'ArrowUp');
    expect(press(textarea, 'ArrowUp')).toBe(true);
    textarea.setSelectionRange(0, 0);
    expect(press(textarea, 'ArrowDown')).toBe(true);
    expect(press(textarea, 'ArrowUp')).toBe(false);
    expect(textarea.value).toBe('old');
  });

  it.each([{ shiftKey: true }, { altKey: true }, { ctrlKey: true }, { metaKey: true }, { isComposing: true }, { keyCode: 229 }])(
    'keeps the native arrows with %o',
    (init) => {
      const { textarea } = renderComposer(['one']);
      expect(press(textarea, 'ArrowUp', init)).toBe(true);
      expect(textarea.value).toBe('');
    },
  );

  it('keeps the native arrows over a selection', () => {
    const { textarea } = renderComposer(['one']);
    type(textarea, 'draft');
    textarea.setSelectionRange(0, 5);
    expect(press(textarea, 'ArrowUp')).toBe(true);
    expect(textarea.value).toBe('draft');
  });

  it('only moves the highlight while the mention list is open', () => {
    const { textarea } = renderComposer(['one']);
    type(textarea, '@TO');
    press(textarea, 'ArrowDown');
    expect(screen.getAllByRole('option')[1]?.getAttribute('aria-selected')).toBe('true');
    press(textarea, 'ArrowUp');
    expect(screen.getAllByRole('option')[0]?.getAttribute('aria-selected')).toBe('true');
    expect(textarea.value).toBe('@TO');
  });

  it('keeps the list closed on a recalled mention, so the arrows browse on', () => {
    const { textarea } = renderComposer(['one', 'ping @TOY-1']);
    press(textarea, 'ArrowUp');
    expect(textarea.value).toBe('ping @TOY-1');
    expect(screen.queryByRole('listbox')).toBeNull();
    press(textarea, 'ArrowUp');
    expect(textarea.value).toBe('one');
  });

  it('ends browsing on an edit, whose text becomes the draft', () => {
    const { textarea } = renderComposer(['one', 'two']);
    press(textarea, 'ArrowUp');
    type(textarea, 'two, edited');
    expect(press(textarea, 'ArrowDown')).toBe(true);
    expect(textarea.value).toBe('two, edited');
    press(textarea, 'ArrowUp');
    expect(textarea.value).toBe('two');
    press(textarea, 'ArrowDown');
    expect(textarea.value).toBe('two, edited');
  });

  it('sends an edited recall as a new message, then starts again from the newest', async () => {
    const { textarea, rerender } = renderComposer(['one', 'two']);
    press(textarea, 'ArrowUp');
    press(textarea, 'ArrowUp');
    type(textarea, 'one again');
    fireEvent.keyDown(textarea, { key: 'Enter' });
    await vi.waitFor(() => expect(textarea.value).toBe(''));
    expect(sendOrchestratorMessage).toHaveBeenCalledWith({ text: 'one again', broadcast: false, mentions: [], projects: [] });
    rerender(<Composer agents={agents} projects={[]} sentTexts={['one', 'two', 'one again']} />);
    press(textarea, 'ArrowUp');
    expect(textarea.value).toBe('one again');
    press(textarea, 'ArrowUp');
    expect(textarea.value).toBe('two');
  });

  it('starts again from the newest after a recalled message is sent as it is', async () => {
    const { textarea, rerender } = renderComposer(['one', 'two']);
    press(textarea, 'ArrowUp');
    press(textarea, 'ArrowUp');
    fireEvent.keyDown(textarea, { key: 'Enter' });
    await vi.waitFor(() => expect(textarea.value).toBe(''));
    rerender(<Composer agents={agents} projects={[]} sentTexts={['one', 'two', 'one']} />);
    press(textarea, 'ArrowUp');
    expect(textarea.value).toBe('one');
    press(textarea, 'ArrowUp');
    expect(textarea.value).toBe('two');
  });
});

describe('Composer project mentions', () => {
  const projects = [
    { name: 'toy-shop', path: '/repos/toy-shop' },
    { name: 'api.v2', path: '/repos/api.v2' },
    { name: 'my-toy', path: '/repos/my-toy' },
  ];
  const labelledGroups = (): [string | null | undefined, (string | null)[]][] =>
    screen.getAllByRole('group').map((group) => [
      document.getElementById(group.getAttribute('aria-labelledby') ?? '')?.textContent,
      within(group)
        .getAllByRole('option')
        .map((option) => option.textContent),
    ]);
  const selected = (): string | null | undefined => screen.getByRole('option', { selected: true }).textContent;

  it('lists agents and projects in two labelled groups filtered by the typed text, prefixes first', () => {
    render(<Composer agents={agents} projects={projects} sentTexts={[]} />);
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    type(textarea, '@ToY');
    expect(screen.getByRole('listbox', { name: 'Agents et projets à mentionner' })).toBeTruthy();
    expect(labelledGroups()).toEqual([
      ['Agents', ['TOY-1Ajouter une ligne', 'TOY-2Ajouter NOTES.md']],
      ['Projets', ['toy-shop/repos/toy-shop', 'my-toy/repos/my-toy']],
    ]);
    type(textarea, '@api');
    expect(labelledGroups()).toEqual([['Projets', ['api.v2/repos/api.v2']]]);
    type(textarea, '@NOTES');
    expect(labelledGroups()).toEqual([['Agents', ['TOY-2Ajouter NOTES.md']]]);
    type(textarea, '@nothing');
    expect(screen.queryByRole('listbox')).toBeNull();
  });

  it('opens on projects alone, without an agent', () => {
    render(<Composer agents={[]} projects={projects} sentTexts={[]} />);
    type(screen.getByRole('combobox') as HTMLTextAreaElement, '@');
    expect(screen.getAllByRole('group')).toHaveLength(1);
    expect(screen.getAllByRole('option')).toHaveLength(3);
  });

  it('moves through both groups with the arrows, wrapping, and keeps the highlighted option in sight', () => {
    const scrolled: (string | null)[] = [];
    Element.prototype.scrollIntoView = function (this: Element) {
      scrolled.push(this.textContent);
    };
    render(<Composer agents={agents} projects={projects} sentTexts={[]} />);
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    type(textarea, '@toy');
    fireEvent.keyDown(textarea, { key: 'ArrowUp' });
    expect(selected()).toBe('my-toy/repos/my-toy');
    expect(textarea.getAttribute('aria-activedescendant')).toBe(screen.getByRole('option', { selected: true }).id);
    expect(scrolled.at(-1)).toBe('my-toy/repos/my-toy');
    fireEvent.keyDown(textarea, { key: 'ArrowDown' });
    expect(selected()).toBe('TOY-1Ajouter une ligne');
    fireEvent.keyDown(textarea, { key: 'ArrowDown' });
    fireEvent.keyDown(textarea, { key: 'ArrowDown' });
    fireEvent.keyDown(textarea, { key: 'Tab' });
    expect(textarea.value).toBe('@toy-shop ');
    Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
  });

  it('inserts a clicked or entered project and sends its name with the message', async () => {
    render(<Composer agents={agents} projects={projects} sentTexts={[]} />);
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    type(textarea, '@api');
    fireEvent.click(screen.getByRole('option', { name: /api\.v2/ }));
    expect(textarea.value).toBe('@api.v2 ');
    type(textarea, '@api.v2 et @my');
    fireEvent.keyDown(textarea, { key: 'Enter' });
    expect(textarea.value).toBe('@api.v2 et @my-toy ');
    fireEvent.keyDown(textarea, { key: 'Enter' });
    await vi.waitFor(() =>
      expect(sendOrchestratorMessage).toHaveBeenCalledWith({
        text: '@api.v2 et @my-toy',
        broadcast: false,
        mentions: [],
        projects: ['api.v2', 'my-toy'],
      }),
    );
  });

  it('closes a list of projects on Escape, then lets Enter send the text as typed', async () => {
    render(<Composer agents={[]} projects={projects} sentTexts={[]} />);
    const textarea = screen.getByRole('combobox') as HTMLTextAreaElement;
    type(textarea, '@toy');
    fireEvent.keyDown(textarea, { key: 'Escape' });
    expect(screen.queryByRole('listbox')).toBeNull();
    fireEvent.keyDown(textarea, { key: 'Enter' });
    await vi.waitFor(() =>
      expect(sendOrchestratorMessage).toHaveBeenCalledWith({ text: '@toy', broadcast: false, mentions: [], projects: [] }),
    );
  });

  it('follows the projects it is given while the list is open', () => {
    const { rerender } = render(<Composer agents={[]} projects={[]} sentTexts={[]} />);
    type(screen.getByRole('combobox') as HTMLTextAreaElement, '@');
    expect(screen.queryByRole('listbox')).toBeNull();
    rerender(<Composer agents={[]} projects={projects} sentTexts={[]} />);
    expect(screen.getAllByRole('option')).toHaveLength(3);
    rerender(<Composer agents={[]} projects={[]} sentTexts={[]} />);
    expect(screen.queryByRole('listbox')).toBeNull();
  });
});
