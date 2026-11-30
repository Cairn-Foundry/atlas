// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import type { ChatMessage, MessageCard } from '@/lib/contract';
import { makeAgent, makeMergeRequest } from '@/test/fixtures';
import { ChatMessageItem } from './ChatMessageItem';

afterEach(cleanup);

const agent = makeAgent({ id: 'a1', ticketRef: 'TOY-1' });

describe('ChatMessageItem', () => {
  it('renders a known @mention as a button that opens the agent session', () => {
    const onOpenAgent = vi.fn();
    render(
      <ChatMessageItem
        message={{ id: 'm1', role: 'user', kind: 'text', text: 'Relance @TOY-1 et @TOY-9', card: null, actions: [], agentId: null, createdAt: '2026-11-22T20:00:00.000Z' }}
        now={Date.parse('2026-11-22T20:05:00.000Z')}
        agents={[agent]}
        onOpenAgent={onOpenAgent}
      />,
    );
    const mention = screen.getByRole('button', { name: '@TOY-1' });
    fireEvent.click(mention);
    expect(onOpenAgent).toHaveBeenCalledWith('a1');
    expect(screen.queryByRole('button', { name: '@TOY-9' })).toBeNull();
    expect(mention.parentElement?.textContent).toBe('Relance @TOY-1 et @TOY-9');
  });

  it.each([
    ['user', 'text'],
    ['assistant', 'text'],
    ['assistant', 'decision'],
  ] as const)('shows project chips next to agent ones in a %s %s message', (role, kind) => {
    const onOpenAgent = vi.fn();
    const card = kind === 'decision' ? { ticketRef: 'TOY-1', steps: [], mergeRequests: [], detail: null } : null;
    render(
      <ChatMessageItem
        message={{ id: 'm7', role, kind, text: 'Relance @TOY-1 sur @shop.', card, actions: [], agentId: null, createdAt: '2026-11-22T20:00:00.000Z' }}
        now={Date.parse('2026-11-22T20:05:00.000Z')}
        agents={[agent]}
        projects={[{ name: 'shop', path: '/repos/shop' }]}
        onOpenAgent={onOpenAgent}
      />,
    );
    expect(screen.getByTitle('Projet shop').textContent).toBe('@shop');
    expect(screen.queryByRole('button', { name: '@shop' })).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: '@TOY-1' }));
    expect(onOpenAgent).toHaveBeenCalledWith('a1');
  });

  it('dims and labels a message of the master only while it waits its turn', () => {
    const item = (isQueued: boolean) => (
      <ChatMessageItem
        message={{ id: 'm8', role: 'user', kind: 'text', text: 'Ensuite, PROJ-2', card: null, actions: [], agentId: null, createdAt: '2026-11-22T20:00:00.000Z' }}
        isQueued={isQueued}
        now={Date.parse('2026-11-22T20:05:00.000Z')}
        agents={[]}
        onOpenAgent={vi.fn()}
      />
    );
    const { rerender } = render(item(true));
    expect(screen.getByText('En attente')).toBeTruthy();
    expect(screen.getByText('Ensuite, PROJ-2').closest('.opacity-60')).not.toBeNull();

    rerender(item(false));
    expect(screen.queryByText('En attente')).toBeNull();
    expect(screen.getByText('Ensuite, PROJ-2').closest('.opacity-60')).toBeNull();
  });

  it('offers to withdraw a message only while it waits its turn', () => {
    const message = { id: 'm8', role: 'user' as const, kind: 'text' as const, text: 'Ensuite, PROJ-2', card: null, actions: [], agentId: null, createdAt: '2026-11-22T20:00:00.000Z' };
    const onWithdraw = vi.fn();
    const item = (isQueued: boolean) => (
      <ChatMessageItem message={message} isQueued={isQueued} onWithdraw={onWithdraw} now={Date.parse('2026-11-22T20:05:00.000Z')} agents={[]} onOpenAgent={vi.fn()} />
    );
    const { rerender } = render(item(true));
    fireEvent.click(screen.getByRole('button', { name: 'Retirer' }));
    expect(onWithdraw).toHaveBeenCalledWith(message);

    rerender(item(false));
    expect(screen.queryByRole('button', { name: 'Retirer' })).toBeNull();
  });

  it('copies the raw text of a message, Markdown included', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    vi.stubGlobal('navigator', { clipboard: { writeText } });
    render(
      <ChatMessageItem
        message={{ id: 'm3', role: 'assistant', kind: 'text', text: 'Agent **lancé**.', card: null, actions: [], agentId: null, createdAt: '2026-11-22T20:00:00.000Z' }}
        now={Date.parse('2026-11-22T20:05:00.000Z')}
        agents={[]}
        onOpenAgent={() => {}}
      />,
    );
    fireEvent.click(screen.getByRole('button', { name: 'Copier' }));
    expect(writeText).toHaveBeenCalledWith('Agent **lancé**.');
    expect(await screen.findByRole('button', { name: 'Copié' })).toBeTruthy();
    vi.unstubAllGlobals();
  });

  it('keeps the copy button as it was when the clipboard API is missing', () => {
    vi.stubGlobal('navigator', {});
    render(
      <ChatMessageItem
        message={{ id: 'm6', role: 'assistant', kind: 'text', text: 'Agent lancé.', card: null, actions: [], agentId: null, createdAt: '2026-11-22T20:00:00.000Z' }}
        now={Date.parse('2026-11-22T20:05:00.000Z')}
        agents={[]}
        onOpenAgent={() => {}}
      />,
    );
    expect(() => fireEvent.click(screen.getByRole('button', { name: 'Copier' }))).not.toThrow();
    expect(screen.getByRole('button', { name: 'Copier' })).toBeTruthy();
    vi.unstubAllGlobals();
  });

  it('shows when the message was sent', () => {
    const sent = new Date(2026, 10, 22, 21, 42);
    render(
      <ChatMessageItem
        message={{ id: 'm2', role: 'assistant', kind: 'text', text: 'Agent lancé.', card: null, actions: [], agentId: null, createdAt: sent.toISOString() }}
        now={new Date(2026, 10, 22, 23, 0).getTime()}
        agents={[]}
        onOpenAgent={() => {}}
      />,
    );
    const time = screen.getByText('21:42');
    expect(time.tagName).toBe('TIME');
    expect(time.getAttribute('datetime')).toBe(sent.toISOString());
  });

  describe('card messages', () => {
    const decision: ChatMessage = {
      id: 'm4',
      role: 'assistant',
      kind: 'decision',
      text: 'Qualification validée, le plan est inutile.',
      card: {
        ticketRef: 'TOY-1',
        mergeRequests: [],
        detail: null,
        steps: [
          { name: 'Qualification', state: 'done' },
          { name: 'Plan', state: 'skipped' },
          { name: 'Développement', state: 'current' },
        ],
      },
      actions: [{ type: 'session' }],
      agentId: 'a1',
      createdAt: '2026-11-22T20:00:00.000Z',
    };
    const renderCard = (message: ChatMessage, onOpenAgent = vi.fn()) =>
      render(<ChatMessageItem message={message} now={Date.parse('2026-11-22T20:05:00.000Z')} agents={[agent]} onOpenAgent={onOpenAgent} />);

    it('shows the state, the ticket, the reason and one segment per step', () => {
      renderCard(decision);
      expect(screen.getByText('Décision')).toBeTruthy();
      expect(screen.getByText('TOY-1')).toBeTruthy();
      expect(screen.getByText('Qualification validée, le plan est inutile.')).toBeTruthy();
      expect(screen.getAllByRole('listitem').map((segment) => segment.textContent)).toEqual([
        'Qualification (terminée)',
        'Plan (retirée)',
        'Développement (en cours)',
      ]);
    });

    it('names the current step under the bar, with its place in the workflow', () => {
      renderCard(decision);
      expect(screen.getByText('Développement')).toBeTruthy();
      expect(screen.getByText('étape 3 sur 3')).toBeTruthy();
    });

    it('labels each kind of card', () => {
      renderCard({ ...decision, kind: 'launch' });
      expect(screen.getByText('Lancement')).toBeTruthy();
      cleanup();
      renderCard({ ...decision, kind: 'workflow' });
      expect(screen.getByText('Parcours modifié')).toBeTruthy();
    });

    it('keeps the copy button, and opens the session from the header without a button of its own', () => {
      const onOpenAgent = vi.fn();
      const { container } = renderCard(decision, onOpenAgent);
      expect(screen.getByRole('button', { name: 'Copier' })).toBeTruthy();
      expect(container.querySelectorAll('.bg-card button')).toHaveLength(1);
      fireEvent.click(screen.getByRole('button', { name: 'Décision, TOY-1, Ouvrir la session' }));
      expect(onOpenAgent).toHaveBeenCalledWith('a1');
    });

    it('renders a text message without action as plain text, even when it carries a card', () => {
      renderCard({ ...decision, kind: 'text', actions: [] });
      expect(screen.queryByText('Décision')).toBeNull();
      expect(screen.queryAllByRole('listitem')).toEqual([]);
    });
  });

  describe('alert cards', () => {
    it.each(['catalogue', 'merge-request'] as const)('still shows the sentence of a %s message stored without what its card needs', (kind) => {
      render(
        <ChatMessageItem
          message={{ id: 'c0', role: 'assistant', kind, text: 'Phrase du démon.', card: null, actions: [{ type: 'session' }], agentId: 'a1', createdAt: '2026-11-22T20:00:00.000Z' }}
          now={0}
          agents={[agent]}
          onOpenAgent={vi.fn()}
        />,
      );
      expect(screen.getByText('Phrase du démon.')).toBeTruthy();
    });

    const renderAlert = (kind: ChatMessage['kind'], extra: Partial<ChatMessage> = {}, card: Partial<MessageCard> = {}, onOpenAgent = vi.fn()) =>
      render(
        <ChatMessageItem
          message={{
            id: 'c1',
            role: 'assistant',
            kind,
            text: 'Phrase du démon.',
            card: { ticketRef: 'TOY-1', steps: [], mergeRequests: [], detail: null, ...card },
            actions: [{ type: 'session' }],
            agentId: 'a1',
            createdAt: '2026-11-22T20:00:00.000Z',
            ...extra,
          }}
          now={0}
          agents={[agent]}
          onOpenAgent={onOpenAgent}
        />,
      );

    it.each([
      ['question', 'Question', "L'agent a besoin de votre aide", 'Répondre'],
      ['blocked', 'Bloqué', "L'agent est bloqué", 'Voir le blocage'],
      ['plan', 'Plan', 'Le plan attend votre validation', 'Relire le plan'],
    ] as const)('calls the master into the session from a %s card', (kind, state, title, action) => {
      const onOpenAgent = vi.fn();
      renderAlert(kind, {}, {}, onOpenAgent);
      expect(screen.getByText(state)).toBeTruthy();
      expect(screen.getByText(title)).toBeTruthy();
      fireEvent.click(screen.getByRole('button', { name: action }));
      expect(onOpenAgent).toHaveBeenCalledWith('a1');
    });

    it.each([
      ['hold', 'les MRs sont en échec', 'Que voulez-vous faire ?'],
      ['repo-undeclared', 'billing', "billing n'est pas un projet déclaré"],
    ] as const)('leaves a %s card to its header, without a foot', (kind, detail, title) => {
      const { container } = renderAlert(kind, {}, { detail });
      expect(screen.getByText(title)).toBeTruthy();
      expect(container.querySelector('.bg-card-foot')).toBeNull();
    });

    it('offers to reopen a session that could not open, with no session to show', () => {
      renderAlert('session-failed', { actions: [{ type: 'resume' }] }, { detail: 'worktree introuvable' });
      expect(screen.getByText('worktree introuvable')).toBeTruthy();
      expect(screen.getByRole('button', { name: 'Rouvrir la session' })).toBeTruthy();
      expect(screen.queryByRole('button', { name: /Ouvrir la session/ })).toBeNull();
    });

    const opened = ['https://git.example/mr/1'];
    it.each([
      [opened, null, 'Livré', 'La MR attend votre relecture'],
      [[...opened, 'https://git.example/mr/2'], null, 'Livré', 'Les MR attendent votre relecture'],
      [[], null, 'Livré', 'Le travail attend votre relecture'],
      [opened, 'la pipeline échoue', 'Livré avec réserve', 'La MR est ouverte'],
      [[], 'un point reste ouvert', 'Livré avec réserve', 'Le travail est terminé'],
    ])('says what a delivery of %j leaves to do, reservation %s', (mergeRequests, detail, state, title) => {
      renderAlert('delivered', { actions: [{ type: 'archive' }] }, { mergeRequests, detail });
      expect(screen.getByText(state)).toBeTruthy();
      expect(screen.getByText(title)).toBeTruthy();
      if (detail !== null) expect(screen.getByText(`Mais ${detail}.`)).toBeTruthy();
    });

    it('shows the command and the log of a failed install', () => {
      renderAlert('install-failed', { actions: [] }, { detail: 'pnpm install, voir setup.log' });
      expect(screen.getByText('Les dépendances ne sont pas installées')).toBeTruthy();
      expect(screen.getByText('pnpm install, voir setup.log')).toBeTruthy();
      expect(screen.getByRole('button', { name: /Ouvrir la session/ })).toBeTruthy();
    });

    it.each([
      ['orchestrator-error', 'Orchestrateur'],
      ['catalogue-rejected', 'Catalogue'],
      ['broadcast', 'Diffusion'],
    ] as const)('gives a %s message a card with its sentence and nothing to click in it', (kind, state) => {
      const { container } = renderAlert(kind, { card: null, actions: [], agentId: null });
      expect(screen.getByText(state)).toBeTruthy();
      expect(screen.getByText('Phrase du démon.')).toBeTruthy();
      expect(container.querySelector('.bg-card button')).toBeNull();
    });

    it('shows the reason of a proposed change rather than the sentence around it', () => {
      renderAlert('catalogue', { agentId: null, actions: [{ type: 'apply-catalogue-change', change: { type: 'disable', id: 'rapport' }, decision: null }] }, { ticketRef: null, detail: 'Plus de rapports.' });
      expect(screen.getByText('Plus de rapports.')).toBeTruthy();
      expect(screen.queryByText('Phrase du démon.')).toBeNull();
    });
  });

  describe('actions', () => {
    const base: ChatMessage = {
      id: 'm5',
      role: 'assistant',
      kind: 'text',
      text: 'Fini.',
      card: null,
      actions: [],
      agentId: 'a1',
      createdAt: '2026-11-22T20:00:00.000Z',
    };
    const renderActions = (actions: ChatMessage['actions'], onOpenAgent = vi.fn()) =>
      render(<ChatMessageItem message={{ ...base, actions }} now={Date.parse('2026-11-22T20:05:00.000Z')} agents={[agent]} onOpenAgent={onOpenAgent} />);

    it('offers no button without actions, even for a message about an agent', () => {
      renderActions([]);
      expect(screen.queryByRole('button', { name: /Ouvrir la session/ })).toBeNull();
      expect(screen.queryByRole('link')).toBeNull();
    });

    it('puts the action that moves forward last in the foot, and the session in the header', () => {
      const { container } = renderActions([{ type: 'link', label: 'Voir la MR', url: 'https://git.example/mr/1' }, { type: 'archive' }, { type: 'session' }]);
      const foot = container.querySelector('.bg-card-foot');
      expect([...(foot?.children ?? [])].map((element) => element.textContent)).toEqual(['Archiver', 'Voir la MR']);
      expect(foot?.contains(screen.getByRole('button', { name: /Ouvrir la session/ }))).toBe(false);
    });

    it('opens a link in a new tab', () => {
      renderActions([{ type: 'link', label: 'Voir la MR', url: 'https://git.example/mr/1' }]);
      const link = screen.getByRole('link', { name: 'Voir la MR' });
      expect(link.getAttribute('href')).toBe('https://git.example/mr/1');
      expect(link.getAttribute('target')).toBe('_blank');
      expect(link.getAttribute('rel')).toBe('noreferrer');
    });

    it('opens the session of the agent', () => {
      const onOpenAgent = vi.fn();
      renderActions([{ type: 'session' }], onOpenAgent);
      fireEvent.click(screen.getByRole('button', { name: /Ouvrir la session/ }));
      expect(onOpenAgent).toHaveBeenCalledWith('a1');
    });

    it('resumes the agent through the API', () => {
      const fetchMock = vi.fn().mockResolvedValue({ ok: true, status: 204 });
      vi.stubGlobal('fetch', fetchMock);
      renderActions([{ type: 'resume' }]);
      fireEvent.click(screen.getByRole('button', { name: 'Rouvrir la session' }));
      expect(fetchMock).toHaveBeenCalledWith('http://daemon.test/api/agents/a1/resume', expect.objectContaining({ method: 'POST' }));
      vi.unstubAllGlobals();
    });

    it('keeps a proposed note in the memory of its project, then disables the button', async () => {
      const fetchMock = vi.fn().mockResolvedValue({ ok: true, status: 204 });
      vi.stubGlobal('fetch', fetchMock);
      renderActions([{ type: 'save-note', repo: 'shop', note: 'API GitLab : gitlab.example.com' }]);
      expect(screen.getByText('Retenir pour le projet shop ?')).toBeTruthy();
      expect(screen.getByText('API GitLab : gitlab.example.com')).toBeTruthy();
      fireEvent.click(screen.getByRole('button', { name: 'Retenir' }));
      expect(fetchMock).toHaveBeenCalledWith(
        'http://daemon.test/api/repos/shop/notes',
        expect.objectContaining({ method: 'POST', body: JSON.stringify({ note: 'API GitLab : gitlab.example.com' }) }),
      );
      await waitFor(() => expect((screen.getByRole('button', { name: 'Retenir' }) as HTMLButtonElement).disabled).toBe(true));
      vi.unstubAllGlobals();
    });

    it('keeps a note meant for every project in the common memory', () => {
      const fetchMock = vi.fn().mockResolvedValue({ ok: true, status: 204 });
      vi.stubGlobal('fetch', fetchMock);
      renderActions([{ type: 'save-note', repo: null, note: 'Assigner le maître aux MR' }]);
      expect(screen.getByText('Retenir pour tous les projets ?')).toBeTruthy();
      fireEvent.click(screen.getByRole('button', { name: 'Retenir' }));
      expect(fetchMock).toHaveBeenCalledWith('http://daemon.test/api/notes', expect.objectContaining({ method: 'POST' }));
      vi.unstubAllGlobals();
    });

    it('shows the files a catalogue change writes and applies it once validated', async () => {
      const fetchMock = vi.fn().mockResolvedValue({ ok: true, status: 204 });
      vi.stubGlobal('fetch', fetchMock);
      const change = { type: 'skill' as const, name: 'house-style', files: { 'SKILL.md': 'Style maison', 'references/rules.md': 'Règles' } };
      renderActions([{ type: 'apply-catalogue-change', change, decision: null }]);
      expect(screen.getByText('Skill house-style')).toBeTruthy();
      expect(screen.getByText('skills/house-style/references/rules.md')).toBeTruthy();
      expect(fetchMock).not.toHaveBeenCalled();
      fireEvent.click(screen.getByRole('button', { name: 'Valider' }));
      expect(fetchMock).toHaveBeenCalledWith(
        `http://daemon.test/api/messages/${base.id}/catalogue-change`,
        expect.objectContaining({ method: 'POST', body: JSON.stringify({ decision: 'applied' }) }),
      );
      expect(await screen.findByText('Catalogue appliqué')).toBeTruthy();
      expect(screen.queryByRole('button', { name: 'Valider' })).toBeNull();
      vi.unstubAllGlobals();
    });

    it('refuses a catalogue change without writing it', async () => {
      const fetchMock = vi.fn().mockResolvedValue({ ok: true, status: 204 });
      vi.stubGlobal('fetch', fetchMock);
      renderActions([{ type: 'apply-catalogue-change', change: { type: 'disable', id: 'rapport' }, decision: null }]);
      fireEvent.click(screen.getByRole('button', { name: 'Refuser' }));
      expect(fetchMock).toHaveBeenCalledWith(
        `http://daemon.test/api/messages/${base.id}/catalogue-change`,
        expect.objectContaining({ body: JSON.stringify({ decision: 'refused' }) }),
      );
      expect(await screen.findByText('Catalogue refusé')).toBeTruthy();
      vi.unstubAllGlobals();
    });

    it('shows a decision the daemon kept, with no button left', () => {
      renderActions([{ type: 'apply-catalogue-change', change: { type: 'enable', id: 'rapport' }, decision: 'refused' }]);
      expect(screen.getByText('Catalogue refusé')).toBeTruthy();
      expect(screen.queryByRole('button', { name: 'Valider' })).toBeNull();
      expect(screen.queryByRole('button', { name: 'Refuser' })).toBeNull();
    });

    it('says in place why the daemon refused a catalogue change', async () => {
      const refusal = 'audit : skills cite un skill absent de skills/ (house-style)';
      vi.stubGlobal('fetch', vi.fn().mockResolvedValue({ ok: false, status: 422, json: () => Promise.resolve({ error: refusal }) }));
      renderActions([{ type: 'apply-catalogue-change', change: { type: 'disable', id: 'rapport' }, decision: null }]);
      fireEvent.click(screen.getByRole('button', { name: 'Valider' }));
      expect(await screen.findByText(refusal)).toBeTruthy();
      expect((screen.getByRole('button', { name: 'Valider' }) as HTMLButtonElement).disabled).toBe(false);
      vi.unstubAllGlobals();
    });

    it('archives the agent, then disables the button', async () => {
      const fetchMock = vi.fn().mockResolvedValue({ ok: true, status: 204 });
      vi.stubGlobal('fetch', fetchMock);
      renderActions([{ type: 'archive' }]);
      fireEvent.click(screen.getByRole('button', { name: 'Archiver' }));
      expect(fetchMock).toHaveBeenCalledWith('http://daemon.test/api/agents/a1/archive', expect.objectContaining({ method: 'POST' }));
      await waitFor(() => expect((screen.getByRole('button', { name: 'Archiver' }) as HTMLButtonElement).disabled).toBe(true));
      vi.unstubAllGlobals();
    });

    it('shows a failure in place and lets the user retry', async () => {
      vi.stubGlobal('fetch', vi.fn().mockResolvedValue({ ok: false, status: 500 }));
      renderActions([{ type: 'resume' }]);
      fireEvent.click(screen.getByRole('button', { name: 'Rouvrir la session' }));
      const retry = await screen.findByRole('button', { name: 'Échec, réessayer' });
      expect((retry as HTMLButtonElement).disabled).toBe(false);
      vi.unstubAllGlobals();
    });

    it.each(['launch', 'decision', 'workflow', 'text'] as const)('keeps the actions inside the frame of a %s card, above the time line', (kind) => {
      const { container } = render(
        <ChatMessageItem
          message={{
            ...base,
            kind,
            card: { ticketRef: 'TOY-1', steps: [], mergeRequests: [], detail: null },
            actions: [{ type: 'link', label: 'Voir la MR', url: 'https://git.example/mr/1' }, { type: 'resume' }, { type: 'archive' }],
          }}
          now={0}
          agents={[agent]}
          onOpenAgent={vi.fn()}
        />,
      );
      const frame = screen.getByText('TOY-1').closest('.bg-card');
      const actions = [screen.getByRole('link', { name: 'Voir la MR' }), screen.getByRole('button', { name: 'Rouvrir la session' }), screen.getByRole('button', { name: 'Archiver' })];
      for (const element of actions) expect(frame?.contains(element)).toBe(true);
      expect(frame?.contains(screen.getByRole('button', { name: 'Copier' }))).toBe(false);
      expect(frame?.contains(container.querySelector('time'))).toBe(false);
      expect(container.querySelector('time')?.parentElement?.nextElementSibling).toBeNull();
    });

    it('closes a card on no foot when opening the session is all there is to do', () => {
      const { container } = render(
        <ChatMessageItem
          message={{ ...base, kind: 'merge-request', card: { ticketRef: 'TOY-1', steps: [], mergeRequests: [], detail: null }, actions: [{ type: 'session' }] }}
          now={0}
          agents={[agent]}
          onOpenAgent={vi.fn()}
        />,
      );
      expect(screen.getByRole('region', { name: 'Merge request TOY-1' })).toBeTruthy();
      expect(container.querySelector('.bg-card-foot')).toBeNull();
    });

    it('applies to plain messages and cards alike', () => {
      renderActions([{ type: 'resume' }]);
      expect(screen.getByRole('button', { name: 'Rouvrir la session' })).toBeTruthy();
      cleanup();
      render(
        <ChatMessageItem
          message={{ ...base, kind: 'launch', card: { ticketRef: 'TOY-1', steps: [], mergeRequests: [], detail: null }, actions: [{ type: 'resume' }] }}
          now={0}
          agents={[agent]}
          onOpenAgent={vi.fn()}
        />,
      );
      expect(screen.getByRole('button', { name: 'Rouvrir la session' })).toBeTruthy();
    });
  });

  describe('selection', () => {
    const base: ChatMessage = { id: 's1', role: 'assistant', kind: 'text', text: 'Fini.', card: null, actions: [], agentId: 'a1', createdAt: '2026-11-22T20:00:00.000Z' };
    const renderMessage = (message: ChatMessage) => render(<ChatMessageItem message={message} now={0} agents={[agent]} onOpenAgent={() => {}} />).container;

    it('lets only the bubble of a user message be selected', () => {
      const root = renderMessage({ ...base, role: 'user' }).firstElementChild;
      expect(root?.classList).toContain('select-none');
      expect(screen.getByText('Fini.').closest('.select-text')).not.toBeNull();
      expect(root?.querySelectorAll('.select-text')).toHaveLength(1);
    });

    it.each(['text', 'decision'] as const)('lets the text of a %s message be selected, not the space around it', (kind) => {
      const card = kind === 'text' ? null : { ticketRef: 'TOY-1', steps: [], mergeRequests: [], detail: null };
      const root = renderMessage({ ...base, kind, card }).firstElementChild;
      expect(root?.classList).toContain('select-none');
      expect(screen.getByText('Fini.').closest('.atlas-markdown')?.classList).toContain('select-text');
    });

    it('lets the files of a catalogue change be selected', () => {
      const change = { type: 'brick' as const, id: 'rapport', content: 'name: Rapport' };
      renderMessage({ ...base, actions: [{ type: 'apply-catalogue-change', change, decision: null }] });
      expect(screen.getByText('name: Rapport').classList).toContain('select-text');
    });

    it('keeps a whole merge request card out of the selection', () => {
      const url = 'https://gitlab.com/team/proj/-/merge_requests/12';
      const card = { ticketRef: 'TOY-1', steps: [], mergeRequests: [url], detail: null };
      const root = renderMessage({ ...base, kind: 'merge-request', card, actions: [{ type: 'session' }] }).firstElementChild;
      expect(root?.classList).toContain('select-none');
      expect(root?.querySelector('.select-text')).toBeNull();
    });
  });

  it('follows the merge requests of its card live, and keeps the link once the agent is gone', () => {
    const url = 'https://gitlab.com/team/proj/-/merge_requests/12';
    const message: ChatMessage = {
      id: 'mr1',
      role: 'assistant',
      kind: 'merge-request',
      text: 'TOY-1 a ouvert sa MR.',
      card: { ticketRef: 'TOY-1', steps: [], mergeRequests: [url], detail: null },
      actions: [{ type: 'session' }],
      agentId: 'a1',
      createdAt: '2026-11-22T20:00:00.000Z',
    };
    const followed = makeAgent({ id: 'a1', ticketRef: 'TOY-1', mergeRequests: [makeMergeRequest({ url, pipeline: 'running', pendingThreads: 1, answeredThreads: 2 })] });
    render(<ChatMessageItem message={message} now={0} agents={[followed]} onOpenAgent={() => {}} />);
    const card = screen.getByRole('region', { name: 'Merge request TOY-1' });
    expect(card.textContent).toContain('proj !12');
    expect(card.textContent).toContain('Pipeline en cours');
    expect(card.textContent).toContain('1 thread à traiter, 2 répondus');
    expect(screen.getByRole('link', { name: 'Ouvrir proj !12 sur la forge' }).getAttribute('href')).toBe(url);
    cleanup();
    render(<ChatMessageItem message={message} now={0} agents={[]} onOpenAgent={() => {}} />);
    expect(screen.getByRole('link', { name: url })).toBeTruthy();
  });
});
