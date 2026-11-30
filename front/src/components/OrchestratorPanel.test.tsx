// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { ChatMessage } from '@/lib/contract';
import { OrchestratorPanel } from './OrchestratorPanel';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.localStorage.clear();
});

function message(id: string, text: string): ChatMessage {
  return { id, role: 'assistant', kind: 'text', text, card: null, actions: [], agentId: null, createdAt: '2026-11-23T00:15:00.000Z' };
}

function renderPanel(messages: ChatMessage[], isBusy = false) {
  return render(
    <OrchestratorPanel messages={messages} agents={[]} isBusy={isBusy} now={Date.parse('2026-11-23T00:16:00.000Z')} onOpenAgent={() => {}} />,
  );
}

/** jsdom lays nothing out: without a width, every press on the thread would be one on its scrollbar. */
function giveThreadAWidth(): void {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(300);
}

describe('OrchestratorPanel', () => {
  // Regression: scrollIntoView also scrolled the window, so in the stacked layout every new
  // message moved the page down to the chat and the board went out of view.
  it('scrolls the thread to the new message without scrolling the page', () => {
    const scrollIntoView = vi.fn();
    Element.prototype.scrollIntoView = scrollIntoView;
    const scrollTo = vi.spyOn(window, 'scrollTo').mockImplementation(() => {});
    vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockReturnValue(640);

    const { container, rerender } = renderPanel([message('m1', 'Bonjour')]);
    rerender(
      <OrchestratorPanel
        messages={[message('m1', 'Bonjour'), message('m2', 'Aucun projet pour l\'instant.')]}
        agents={[]}
        isBusy={false}
        now={Date.parse('2026-11-23T00:16:00.000Z')}
        onOpenAgent={() => {}}
      />,
    );

    const thread = container.querySelector<HTMLElement>('[aria-live="polite"]');
    expect(thread?.scrollTop).toBe(640);
    expect(scrollIntoView).not.toHaveBeenCalled();
    expect(scrollTo).not.toHaveBeenCalled();
  });

  it('keeps the space between and around the messages out of the selection', () => {
    const { container } = renderPanel([message('m1', 'Bonjour')]);
    expect(container.querySelector('[aria-live="polite"]')?.classList).toContain('select-none');
  });

  // fireEvent answers false when the press was prevented: WebKit then starts no selection.
  it('starts no selection from a press outside the text of a message', () => {
    giveThreadAWidth();
    const { container } = renderPanel([{ ...message('m1', 'Bonjour'), actions: [{ type: 'link', label: 'Voir la MR', url: 'https://git.example/mr/1' }] }]);
    const thread = container.querySelector('[aria-live="polite"]') as HTMLElement;
    expect(fireEvent.mouseDown(thread)).toBe(false);
    expect(fireEvent.mouseDown(container.querySelector('time') as HTMLElement)).toBe(false);
    expect(fireEvent.mouseDown(screen.getByRole('link', { name: 'Voir la MR' }))).toBe(false);
  });

  it('leaves a press on the text of a message, and one of another button, to the browser', () => {
    giveThreadAWidth();
    const { container } = renderPanel([message('m1', 'Bonjour')]);
    expect(fireEvent.mouseDown(screen.getByText('Bonjour'))).toBe(true);
    expect(fireEvent.mouseDown(container.querySelector('[aria-live="polite"]') as HTMLElement, { button: 2 })).toBe(true);
  });

  it('leaves a press on the scrollbar of the thread to the browser', () => {
    giveThreadAWidth();
    const { container } = renderPanel([message('m1', 'Bonjour')]);
    const thread = container.querySelector('[aria-live="polite"]') as HTMLElement;
    const pressAt = (offsetX: number): boolean => {
      const press = new MouseEvent('mousedown', { bubbles: true, cancelable: true });
      Object.defineProperty(press, 'offsetX', { value: offsetX });
      return fireEvent(thread, press);
    };
    expect(pressAt(305)).toBe(true);
    expect(pressAt(299)).toBe(false);
  });

  it('shows the thinking indicator while busy, and the empty state otherwise', () => {
    const { rerender } = renderPanel([], true);
    expect(screen.getByText("L'orchestrateur réfléchit")).toBeTruthy();
    expect(screen.queryByText(/Nouvelle conversation\./)).toBeNull();
    rerender(<OrchestratorPanel messages={[]} agents={[]} isBusy={false} now={0} onOpenAgent={() => {}} />);
    expect(screen.queryByText("L'orchestrateur réfléchit")).toBeNull();
    expect(screen.getByText(/Nouvelle conversation\. Donnez un ticket/)).toBeTruthy();
  });

  it('starts a new conversation, disabled while busy', async () => {
    const fetchMock = vi.spyOn(globalThis, 'fetch').mockResolvedValue(new Response(null, { status: 204 }));
    const { rerender } = renderPanel([message('m1', 'Bonjour')], true);
    const button = screen.getByRole('button', { name: 'Nouvelle conversation' });
    expect((button as HTMLButtonElement).disabled).toBe(true);
    rerender(<OrchestratorPanel messages={[message('m1', 'Bonjour')]} agents={[]} isBusy={false} now={0} onOpenAgent={() => {}} />);
    fireEvent.click(screen.getByRole('button', { name: 'Nouvelle conversation' }));
    await waitFor(() => expect(fetchMock).toHaveBeenCalledWith('http://daemon.test/api/orchestrator/reset', expect.objectContaining({ method: 'POST' })));
  });

  it('shows why the reset was refused', async () => {
    vi.spyOn(globalThis, 'fetch').mockResolvedValue(
      new Response(JSON.stringify({ error: "l'orchestrateur réfléchit encore" }), { status: 409 }),
    );
    renderPanel([message('m1', 'Bonjour')]);
    fireEvent.click(screen.getByRole('button', { name: 'Nouvelle conversation' }));
    expect(await screen.findByText("l'orchestrateur réfléchit encore")).toBeTruthy();
  });

  it('widens with the arrow keys, remembers it, and restores the default on a double click', () => {
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 320, 800));
    renderPanel([]);
    const handle = screen.getByRole('separator');
    const panel = screen.getByRole('complementary');

    fireEvent.keyDown(handle, { key: 'ArrowLeft' });
    expect(panel.style.getPropertyValue('--orchestrator-width')).toBe('336px');
    expect(window.localStorage.getItem('atlas-orchestrator-width')).toBe('336');

    fireEvent.doubleClick(handle);
    expect(panel.style.getPropertyValue('--orchestrator-width')).toBe('');
    expect(window.localStorage.getItem('atlas-orchestrator-width')).toBeNull();
  });

  it('opens at the width it was left at', () => {
    window.localStorage.setItem('atlas-orchestrator-width', '400');
    renderPanel([]);
    expect(screen.getByRole('complementary').style.getPropertyValue('--orchestrator-width')).toBe('400px');
    expect(screen.getByRole('separator').getAttribute('aria-valuenow')).toBe('400');
  });
});
