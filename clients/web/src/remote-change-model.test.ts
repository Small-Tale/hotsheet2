import { describe, expect, it } from 'vitest';

import {
  emptyRemoteChangeDraft,
  projectRemoteChangeBindings,
  remoteChangeBindingSummary,
  remoteChangeBindingWrite,
  remoteChangeConnectionSummary,
  remoteChangeConnectionWrite,
  remoteChangeDraftFromForm,
  remoteChangeDraftProblem,
  remoteChangeHealthBadge,
  remoteChangeHealthDetail,
  remoteChangeRepositoryLabel,
  remoteChangeSentence,
  remoteChangeSourceLabel,
  remoteChangeSourceName,
  remoteChangeTestSummary,
} from './remote-change-model';
import { type RemoteChangeList, remoteChangeListSchema } from './remote-change-response-schema';

const NOW = Date.UTC(2026, 11, 19, 12);
const CODE = 'checkout:code-0123456789ab';
const STORE = 'store:01STORE';

function list(): RemoteChangeList {
  const code = {
    source: CODE,
    connection: 'hints',
    channel: 'code',
    repository: { full_name: 'owner/code' },
    refs: ['refs/heads/*'],
  };
  return {
    plugins: [
      {
        id: 'ably',
        display_name: 'Ably',
        contract: 1,
        settings: [
          { key: 'endpoint', label: 'Realtime endpoint', required: false, help: 'wss://host' },
          { key: 'region', label: 'Region', required: true, help: 'eu' },
        ],
        credential: true,
        credential_help: 'An Ably API key',
      },
    ],
    connections: [{ id: 'hints', plugin: 'ably', settings: {}, credential: 'stored', bindings: [code] }],
    bindings: [
      code,
      // Another project's binding on the same machine is not this project's.
      { source: 'store:OTHER', connection: 'hints', channel: 'x', repository: { id: 7 }, refs: ['refs/heads/*'] },
    ],
    sources_available: [
      { source: CODE, kind: 'code', label: 'app', repository: 'owner/code' },
      {
        source: STORE,
        kind: 'store',
        label: 'tickets',
        connection_id: 'c1',
        repository: 'owner/tickets',
        last_sync_at: new Date(NOW - 120_000).toISOString(),
      },
    ],
    health: { connections: {}, sources: {} },
  };
}

function form(fields: Record<string, string>): FormData {
  const data = new FormData();
  for (const [name, value] of Object.entries(fields)) data.set(name, value);
  return data;
}

describe('remote-change model (HS2-9DHKTF)', () => {
  it('parses the server answer and defaults a health snapshot from an older server', () => {
    const answer = { ...list(), health: { connections: { hints: { state: 'connected', since_ms: 1 } } } };
    const parsed = remoteChangeListSchema.parse(answer);
    expect(parsed.health.sources).toEqual({});
    expect(remoteChangeListSchema.safeParse({ ...answer, connections: [{ id: 'x' }] }).success).toBe(false);
    // A credential is a state, never a value.
    expect(
      remoteChangeListSchema.safeParse({
        ...answer,
        connections: [{ id: 'x', plugin: 'ably', settings: {}, credential: 'synthetic-value', bindings: [] }],
      }).success,
    ).toBe(false);
  });

  it('names each health state with its tone and time', () => {
    expect(remoteChangeHealthBadge(undefined)).toEqual({ label: 'Not Connected', tone: 'neutral' });
    expect(remoteChangeHealthBadge({ state: 'idle' }).label).toBe('Not Connected');
    expect(remoteChangeHealthBadge({ state: 'connecting' })).toEqual({ label: 'Connecting', tone: 'neutral' });
    expect(remoteChangeHealthBadge({ state: 'connected', since_ms: 1 })).toEqual({
      label: 'Connected',
      tone: 'success',
    });
    expect(remoteChangeHealthBadge({ state: 'reconnecting' }).tone).toBe('warning');
    expect(remoteChangeHealthBadge({ state: 'auth_failed' })).toEqual({ label: 'Credential Refused', tone: 'danger' });
    expect(remoteChangeHealthBadge({ state: 'misconfigured' }).tone).toBe('danger');
    expect(remoteChangeHealthDetail({ state: 'connected', since_ms: NOW - 3_600_000 }, NOW)).toMatch(
      /^Connected .+\.$/,
    );
    expect(remoteChangeHealthDetail({ state: 'connected' }, NOW)).toBe('Connected.');
    expect(remoteChangeHealthDetail({ state: 'reconnecting', retry_in_ms: 8_400 }, NOW)).toBe(
      'Connection lost; retrying in 8 s.',
    );
    expect(remoteChangeHealthDetail({ state: 'reconnecting', retry_in_ms: 10 }, NOW)).toContain('in 1 s');
    expect(remoteChangeHealthDetail({ state: 'reconnecting' }, NOW)).toBe('Connection lost; reconnecting.');
    expect(remoteChangeHealthDetail({ state: 'auth_failed' }, NOW)).toContain('Replace it');
    expect(remoteChangeHealthDetail({ state: 'misconfigured' }, NOW)).toContain('settings');
    expect(remoteChangeHealthDetail({ state: 'connecting' }, NOW)).toBe('Connecting.');
    expect(remoteChangeHealthDetail(undefined, NOW)).toContain('nothing is bound');
  });

  it('summarizes connections, tests, sources and only this project’s bindings', () => {
    const answer = list();
    const [connection] = answer.connections;
    expect(remoteChangeConnectionSummary(connection!, answer.plugins)).toBe('Ably · credential stored · 1 binding');
    expect(
      remoteChangeConnectionSummary(
        { id: 'x', plugin: 'other', settings: { endpoint: 'wss://e' }, credential: 'missing', bindings: [] },
        answer.plugins,
      ),
    ).toBe('other · no credential · endpoint wss://e · not bound');
    expect(
      remoteChangeConnectionSummary(
        { ...connection!, credential: null, bindings: [...connection!.bindings, ...connection!.bindings] },
        answer.plugins,
      ),
    ).toBe('Ably · 2 bindings');
    expect(remoteChangeTestSummary({ connection: 'hints', ok: true })).toContain('Ready');
    expect(
      remoteChangeTestSummary({ connection: 'hints', ok: false, error: 'no credential', next_steps: ['store it'] }),
    ).toBe('no credential Next: store it');
    expect(remoteChangeTestSummary({ connection: 'hints', ok: false })).toBe('The test failed.');

    const rows = projectRemoteChangeBindings(answer);
    expect(rows.map((row) => row.binding.source)).toEqual([CODE]);
    expect(projectRemoteChangeBindings(undefined)).toEqual([]);
    expect(remoteChangeSourceLabel(answer.sources_available[0]!)).toBe('Code repository (app)');
    expect(remoteChangeSourceLabel(answer.sources_available[1]!)).toBe('Ticket store tickets');
    expect(remoteChangeSourceName(answer, STORE)).toBe('Ticket store tickets');
    expect(remoteChangeSourceName(answer, 'store:OTHER')).toBe('store:OTHER');
    expect(remoteChangeSourceName(undefined, CODE)).toBe(CODE);
    expect(remoteChangeSentence('an API key')).toBe('An API key');
    expect(remoteChangeSentence('')).toBe('');
    expect(remoteChangeRepositoryLabel(answer.bindings[1]!)).toBe('#7');
    expect(remoteChangeRepositoryLabel({ ...answer.bindings[1]!, repository: { id: 7, full_name: 'o/n' } })).toBe(
      'o/n (#7)',
    );
    expect(remoteChangeRepositoryLabel({ ...answer.bindings[1]!, repository: {} })).toBe('');

    const store = answer.sources_available[1]!;
    const summary = remoteChangeBindingSummary(
      {
        source: STORE,
        connection: 'hints',
        channel: 't',
        repository: { full_name: 'owner/tickets' },
        refs: ['a', 'b'],
      },
      store,
      NOW - 60_000,
      NOW,
    );
    expect(summary.follows).toBe('hints · channel t · owner/tickets · a, b');
    expect(summary.activity).toMatch(/^Last hint .+ · last synced .+$/);
    expect(remoteChangeBindingSummary(answer.bindings[0]!, answer.sources_available[0]!, undefined, NOW).activity).toBe(
      'No hint yet',
    );
  });

  it('starts a draft from the first source and connection and keeps typed fields across swaps', () => {
    const answer = list();
    const draft = emptyRemoteChangeDraft(answer);
    expect(draft).toMatchObject({ plugin: 'ably', source: CODE, connection: 'hints', repository: 'owner/code' });
    expect(emptyRemoteChangeDraft()).toMatchObject({ plugin: '', source: '', connection: '', repository: '' });

    const added = remoteChangeDraftFromForm(
      form({
        'remote-change-id': ' hints ',
        'remote-change-plugin': 'ably',
        'remote-change-setting-endpoint': 'wss://e',
        'remote-change-setting-unknown': 'ignored',
        'remote-change-credential': 'synthetic-never-in-the-draft',
      }),
      draft,
      answer,
    );
    expect(added.id).toBe('hints');
    expect(added.settings).toEqual({ endpoint: 'wss://e' });
    expect(JSON.stringify(added)).not.toContain('synthetic-never-in-the-draft');

    // Choosing another source suggests its repository, unless one was typed for the previous source.
    const swapped = remoteChangeDraftFromForm(
      form({ 'remote-change-source': STORE, 'remote-change-repository': 'owner/code' }),
      draft,
      answer,
    );
    expect(swapped.repository).toBe('owner/tickets');
    const typed = remoteChangeDraftFromForm(form({ 'remote-change-repository': 'someone/else' }), draft, answer);
    const kept = remoteChangeDraftFromForm(
      form({ 'remote-change-source': STORE, 'remote-change-repository': 'someone/else' }),
      typed,
      answer,
    );
    expect(kept.repository).toBe('someone/else');
    expect(kept.source).toBe(STORE);
    const unknown = remoteChangeDraftFromForm(form({ 'remote-change-source': 'store:GONE' }), draft, answer);
    expect(unknown.repository).toBe('');
  });

  it('refuses incomplete drafts before any write', () => {
    const answer = list();
    const base = { ...emptyRemoteChangeDraft(answer), id: 'hints', settings: { region: 'eu' } };
    expect(remoteChangeDraftProblem('add', { ...base, id: 'Bad Id' }, answer)).toContain('An ID');
    expect(remoteChangeDraftProblem('add', { ...base, id: '-x' }, answer)).toContain('An ID');
    expect(remoteChangeDraftProblem('add', { ...base, plugin: 'gone' }, answer)).toBe('Choose a service.');
    expect(remoteChangeDraftProblem('add', { ...base, settings: {} }, answer)).toBe('Enter the Region.');
    expect(remoteChangeDraftProblem('add', base, answer)).toBeUndefined();
    expect(remoteChangeDraftProblem('credential', base, answer)).toBeUndefined();

    const bind = { ...base, channel: 'code' };
    expect(remoteChangeDraftProblem('bind', { ...bind, source: '' })).toBe('Choose a source.');
    expect(remoteChangeDraftProblem('bind', { ...bind, connection: '' })).toBe('Add a connection first.');
    expect(remoteChangeDraftProblem('bind', { ...bind, channel: 'has space' })).toContain('channel');
    expect(remoteChangeDraftProblem('bind', { ...bind, channel: 'x'.repeat(129) })).toContain('channel');
    expect(remoteChangeDraftProblem('bind', { ...bind, repository: '' })).toContain('owner/name');
    expect(remoteChangeDraftProblem('bind', { ...bind, repository: 'nope' })).toBe(
      'Write the repository as owner/name.',
    );
    expect(remoteChangeDraftProblem('bind', { ...bind, repository: '', repositoryId: '12' })).toBeUndefined();
    expect(remoteChangeDraftProblem('bind', { ...bind, repositoryId: '1e3' })).toBe('A repository ID is a number.');
    expect(remoteChangeDraftProblem('bind', { ...bind, refs: 'heads/main' })).toContain('must start with refs/');
    expect(remoteChangeDraftProblem('bind', { ...bind, refs: 'refs/*/x' })).toContain('one “*”');
    expect(
      remoteChangeDraftProblem('bind', { ...bind, refs: Array.from({ length: 17 }, (_, i) => `refs/${i}`).join(',') }),
    ).toContain('16');
    expect(remoteChangeDraftProblem('bind', { ...bind, refs: 'refs/heads/main, refs/tags/*' })).toBeUndefined();
  });

  it('builds writes without empty settings and with the default refs', () => {
    const answer = list();
    const draft = { ...emptyRemoteChangeDraft(answer), id: 'hints', settings: { endpoint: '', region: 'eu' } };
    expect(remoteChangeConnectionWrite(draft, answer)).toEqual({ plugin: 'ably', settings: { region: 'eu' } });
    expect(remoteChangeConnectionWrite(draft)).toEqual({ plugin: 'ably', settings: {} });
    expect(remoteChangeBindingWrite({ ...draft, channel: 'code' })).toEqual({
      source: CODE,
      connection: 'hints',
      channel: 'code',
      repository: 'owner/code',
      refs: ['refs/heads/*'],
    });
    expect(
      remoteChangeBindingWrite({ ...draft, channel: 'c', repository: '', repositoryId: '42', refs: 'refs/a refs/b' }),
    ).toEqual({ source: CODE, connection: 'hints', channel: 'c', repository_id: 42, refs: ['refs/a', 'refs/b'] });
  });
});
