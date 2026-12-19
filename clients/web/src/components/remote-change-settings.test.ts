import { describe, expect, it } from 'vitest';

import { emptyRemoteChangeDraft } from '../remote-change-model';
import type { RemoteChangeList } from '../remote-change-response-schema';
import { RemoteChangeDialog } from './remote-change-dialog';
import { RemoteChangeSettings } from './remote-change-settings';

const NOW = Date.UTC(2026, 11, 19, 12);
const CODE = 'checkout:code-0123456789ab';
const STORE = 'store:01STORE';

function list(): RemoteChangeList {
  const store = {
    source: STORE,
    connection: 'hints',
    channel: 'tickets',
    repository: { id: 42, full_name: 'owner/tickets' },
    refs: ['refs/heads/main'],
  };
  return {
    plugins: [
      {
        id: 'ably',
        display_name: 'Ably',
        contract: 1,
        settings: [{ key: 'endpoint', label: 'Realtime endpoint', required: false, help: 'wss://host' }],
        credential: true,
        credential_help: 'An Ably API key',
      },
    ],
    connections: [
      { id: 'hints', plugin: 'ably', settings: {}, credential: 'stored', bindings: [store] },
      { id: 'spare', plugin: 'ably', settings: {}, credential: 'missing', bindings: [] },
    ],
    bindings: [store],
    sources_available: [
      { source: CODE, kind: 'code', label: 'app', repository: 'owner/app' },
      { source: STORE, kind: 'store', label: 'tickets', repository: 'owner/tickets', last_sync_at: null },
    ],
    health: {
      connections: { hints: { state: 'connected', since_ms: NOW - 60_000 }, spare: { state: 'idle' } },
      sources: { [STORE]: { last_event_ms: NOW - 30_000 } },
    },
  };
}

describe('RemoteChangeSettings (HS2-9DHKTF)', () => {
  it('lists the machine’s connections with health and menus and this project’s bindings with Unbind', () => {
    const markup = String(RemoteChangeSettings({ list: list(), now: NOW }));
    expect(markup).toContain('This Machine');
    expect(markup).toContain('This Project');
    expect(markup).toContain('incoming webhook');
    expect(markup).toContain('data-remote-change-row="hints"');
    expect(markup).toContain('Ably · credential stored · 1 binding');
    expect(markup).toContain('data-remote-change-state="connected"');
    expect(markup).toContain('Connected');
    const hints = markup.slice(
      markup.indexOf('data-remote-change-row="hints"'),
      markup.indexOf('data-remote-change-row="spare"'),
    );
    expect(hints).toContain('Replace Credential…');
    const spare = markup.slice(markup.indexOf('data-remote-change-row="spare"'));
    expect(spare).toContain('Store Credential…');
    expect(spare).toContain('Not Connected');
    expect(markup).toContain('Ticket store tickets');
    expect(markup).toContain('hints · channel tickets · owner/tickets (#42) · refs/heads/main');
    expect(markup).toContain('Last hint');
    expect(markup).toContain('unbind-remote-change-source');
    expect(markup).toContain('Bind Source…');
  });

  it('prefers pushed health, shows test results, and disables a busy row’s menu', () => {
    const markup = String(
      RemoteChangeSettings({
        list: list(),
        health: { connections: { hints: { state: 'auth_failed' } }, sources: {} },
        tests: { spare: { connection: 'spare', ok: false, error: 'no credential is stored' } },
        busy: ['connection:spare'],
        now: NOW,
      }),
    );
    expect(markup).toContain('Credential Refused');
    expect(markup).toContain('data-remote-change-test="spare"');
    expect(markup).toContain('no credential is stored');
    expect(markup).toContain('No hint yet');
  });

  it('shows loading, empty and failed states', () => {
    expect(String(RemoteChangeSettings({}))).toContain('Loading Remote Changes…');
    const empty = String(
      RemoteChangeSettings({
        list: { ...list(), connections: [], bindings: [], health: { connections: {}, sources: {} } },
      }),
    );
    expect(empty).toContain('No connections on this machine.');
    expect(empty).toContain('Nothing in this project is bound.');
    const failed = String(RemoteChangeSettings({ error: 'unreachable', failed: 'read' }));
    expect(failed).toContain('Remote changes could not be loaded');
    expect(failed).toContain('retry-remote-change');
    expect(failed).not.toContain('Loading');
    const refused = String(RemoteChangeSettings({ list: list(), error: 'conflict', failed: 'write' }));
    expect(refused).toContain('The change was not made');
    expect(refused).not.toContain('retry-remote-change');
  });
});

describe('RemoteChangeDialog (HS2-9DHKTF)', () => {
  const draft = emptyRemoteChangeDraft(list());

  it('renders nothing when closed and each kind’s fields when open', () => {
    expect(String(RemoteChangeDialog({}))).toBe('');
    const add = String(
      RemoteChangeDialog({ state: { projectId: 'p1', kind: 'add', session: 1, draft }, list: list() }),
    );
    expect(add).toContain('Add Connection');
    expect(add).toContain('name="remote-change-id"');
    expect(add).toContain('name="remote-change-setting-endpoint"');
    expect(add).toContain('name="remote-change-credential"');
    expect(add).toContain('type="password"');

    const credential = String(
      RemoteChangeDialog({
        state: { projectId: 'p1', kind: 'credential', session: 2, draft, connection: 'hints', replacing: true },
        list: list(),
        compact: true,
      }),
    );
    expect(credential).toContain('Replace Credential for hints');
    expect(credential).toContain('An Ably API key');
    expect(credential).toContain('bottom-sheet');

    const bind = String(
      RemoteChangeDialog({
        state: { projectId: 'p1', kind: 'bind', session: 3, draft, error: 'Write the repository as owner/name.' },
        list: list(),
      }),
    );
    expect(bind).toContain('Code repository (app)');
    expect(bind).toContain('name="remote-change-channel"');
    expect(bind).toContain('value="owner/app"');
    expect(bind).toContain('Write the repository as owner/name.');
    const noConnections = String(
      RemoteChangeDialog({
        state: { projectId: 'p1', kind: 'bind', session: 4, draft },
        list: { ...list(), connections: [] },
      }),
    );
    expect(noConnections).toContain('Add a connection first.');
  });

  it('never prefills a credential value', () => {
    const markup = String(
      RemoteChangeDialog({
        state: { projectId: 'p1', kind: 'credential', session: 1, draft, connection: 'spare' },
        list: list(),
      }),
    );
    expect(markup).toContain('Store Credential for spare');
    expect(markup).toMatch(/name="remote-change-credential"[^>]*value=""|value=""[^>]*name="remote-change-credential"/);
  });
});
