// Copyright (C) 2026 Benjamin Bonneton and the Cairn Foundry contributors
// SPDX-License-Identifier: AGPL-3.0-or-later

import { describe, expect, it } from 'vitest';
import { makeAgent } from '@/test/fixtures';
import {
  activeMentionQuery,
  insertMention,
  mentionCandidates,
  mentionProjectCandidates,
  mentionedAgentIds,
  mentionedProjectNames,
  splitMentions,
} from './mentions';

const toy1 = makeAgent({ id: 'a1', ticketRef: 'TOY-1', title: 'Ajouter une ligne au README' });
const toy12 = makeAgent({ id: 'a12', ticketRef: 'TOY-12', title: 'Export CSV' });
const proj = makeAgent({ id: 'p7', ticketRef: 'PROJ-7', title: 'Relances par e-mail' });
const agents = [toy12, proj, toy1];

describe('activeMentionQuery', () => {
  it('finds the mention typed at the caret', () => {
    expect(activeMentionQuery('@', 1)).toEqual({ start: 0, query: '' });
    expect(activeMentionQuery('Relance @TO', 11)).toEqual({ start: 8, query: 'TO' });
  });

  it('ignores an @ inside a word, after a space was typed, or before the caret', () => {
    expect(activeMentionQuery('mail@to', 7)).toBeNull();
    expect(activeMentionQuery('@TOY-1 et', 9)).toBeNull();
    expect(activeMentionQuery('a @TO b', 1)).toBeNull();
  });
});

describe('mentionCandidates', () => {
  it('matches ticket ref or title, case-insensitive, ref prefixes first', () => {
    expect(mentionCandidates(agents, 'to').map((agent) => agent.ticketRef)).toEqual(['TOY-1', 'TOY-12']);
    expect(mentionCandidates(agents, 'e-mail').map((agent) => agent.ticketRef)).toEqual(['PROJ-7']);
    expect(mentionCandidates(agents, '')).toHaveLength(3);
    expect(mentionCandidates(agents, '', 2)).toHaveLength(2);
    expect(mentionCandidates(agents, 'zzz')).toEqual([]);
  });
});

describe('insertMention', () => {
  it('replaces the typed query with the ticket ref and a space', () => {
    expect(insertMention('Relance @TO', { start: 8, query: 'TO' }, 11, 'TOY-1')).toEqual({ text: 'Relance @TOY-1 ', caret: 15 });
  });

  it('keeps the text after the caret without doubling spaces', () => {
    expect(insertMention('@pr merci', { start: 0, query: 'pr' }, 3, 'PROJ-7')).toEqual({ text: '@PROJ-7 merci', caret: 8 });
  });

  it('keeps the line break that follows the mention', () => {
    expect(insertMention('@pr\nsuite', { start: 0, query: 'pr' }, 3, 'PROJ-7')).toEqual({ text: '@PROJ-7 \nsuite', caret: 8 });
  });
});

describe('mentionedAgentIds', () => {
  it('returns the agents whose token is still in the text, without prefix collisions', () => {
    expect(mentionedAgentIds('Relance @TOY-12, puis @proj-7.', agents)).toEqual(['a12', 'p7']);
    expect(mentionedAgentIds('@TOY-1 et @TOY-1', agents)).toEqual(['a1']);
    expect(mentionedAgentIds('mail@TOY-1 TOY-1', agents)).toEqual([]);
  });

  it('returns every agent that shares a mentioned ticket ref, the chip opening the newest', () => {
    const shared = ['TOY-1', '#42', 'toy-1', '#42'].map((ticketRef, index) => makeAgent({ id: `s${index}`, ticketRef }));
    expect(mentionedAgentIds('voir @Toy-1', shared)).toEqual(['s0', 's2']);
    expect(mentionedAgentIds('voir @#42', shared)).toEqual(['s1', 's3']);
    expect(splitMentions('@TOY-1 @#42', shared).flatMap((segment) => (segment.type === 'mention' ? [segment.agent.id] : []))).toEqual([
      's2',
      's3',
    ]);
  });
});

describe('ticket refs a plain token cannot hold', () => {
  const issue = makeAgent({ id: 'i42', ticketRef: '#42' });
  const remote = makeAgent({ id: 'r42', ticketRef: 'owner/repo#42' });
  const spaced = makeAgent({ id: 's1', ticketRef: 'fix login' });
  const odd = [issue, remote, spaced];

  it('sends and splits out the agents they name', () => {
    expect(mentionedAgentIds('voir @#42, @Owner/Repo#42. Puis @fix login', odd)).toEqual(['i42', 'r42', 's1']);
    expect(splitMentions('voir @#42 ici', odd)).toEqual([
      { type: 'text', value: 'voir ' },
      { type: 'mention', agent: issue, value: '@#42' },
      { type: 'text', value: ' ici' },
    ]);
  });

  it('does not find them inside a longer ref', () => {
    expect(mentionedAgentIds('@#421 @#42-bis @#42.1 @fix logins mail@#42', odd)).toEqual([]);
  });

  it('wins over a project named like their start', () => {
    const owner = [{ name: 'owner', path: '/repos/owner' }];
    expect(mentionedProjectNames('@owner/repo#42', odd, owner)).toEqual([]);
    expect(mentionedProjectNames('@owner', odd, owner)).toEqual(['owner']);
  });
});

describe('splitMentions', () => {
  it('splits known mentions out of the text', () => {
    expect(splitMentions('Relance @TOY-1, merci', agents)).toEqual([
      { type: 'text', value: 'Relance ' },
      { type: 'mention', agent: toy1, value: '@TOY-1' },
      { type: 'text', value: ', merci' },
    ]);
  });

  it('leaves unknown mentions and plain text alone', () => {
    expect(splitMentions('@INCONNU-3 et rien', agents)).toEqual([{ type: 'text', value: '@INCONNU-3 et rien' }]);
    expect(splitMentions('', agents)).toEqual([]);
  });
});

const project = (name: string) => ({ name, path: `/repos/${name}` });
const projects = ['web-api', 'api', 'api.v2', 'my_lib', 'toy-1', 'tools_'].map(project);

describe('mentionProjectCandidates', () => {
  it('matches the name, case-insensitive, prefixes first, within the limit', () => {
    expect(mentionProjectCandidates(projects, 'API').map((found) => found.name)).toEqual(['api', 'api.v2', 'web-api']);
    expect(mentionProjectCandidates(projects, 'repos')).toEqual([]);
    expect(mentionProjectCandidates([...projects, project('zed')], '')).toHaveLength(6);
  });
});

describe('project mentions', () => {
  const names = (text: string): string[] => mentionedProjectNames(text, agents, projects);

  it('reads a dotted, dashed or underscored name whole', () => {
    expect(names('Voir @api.v2')).toEqual(['api.v2']);
    expect(names('@api.v3 et @web-api-bis, @my_lib2')).toEqual([]);
    expect(names('@Web-API puis @my_lib puis @tools_')).toEqual(['web-api', 'my_lib', 'tools_']);
  });

  it('leaves trailing punctuation as text', () => {
    expect(splitMentions('Dans @api. Puis (@api.v2) @my_lib_', agents, projects).map((segment) => segment.value)).toEqual([
      'Dans ',
      '@api',
      '. Puis (@api.v2) ',
      '@my_lib',
      '_',
    ]);
    expect(names('@api.v2... et @api, @my_lib!')).toEqual(['api', 'api.v2', 'my_lib']);
  });

  it('gives the agent the name a ticket ref and a project share', () => {
    expect(splitMentions('@toy-1', agents, projects)).toEqual([{ type: 'mention', agent: toy1, value: '@toy-1' }]);
    expect(mentionedAgentIds('@toy-1', agents)).toEqual(['a1']);
    expect(names('@toy-1')).toEqual([]);
  });
});
