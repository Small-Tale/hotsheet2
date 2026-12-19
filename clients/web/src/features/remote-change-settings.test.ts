import { describe, expect, it, vi } from 'vitest';

import type { RemoteChangeList } from '../remote-change-response-schema';
import {
  createRemoteChangeSettings,
  REMOTE_CHANGE_CREDENTIAL_FIELD,
  type RemoteChangeTransport,
} from './remote-change-settings';

const CREDENTIAL = 'synthetic-remote-change-credential';
const CODE = 'checkout:code-0123456789ab';

function answer(overrides: Partial<RemoteChangeList> = {}): RemoteChangeList {
  return {
    plugins: [
      {
        id: 'ably',
        display_name: 'Ably',
        contract: 1,
        settings: [{ key: 'endpoint', label: 'Endpoint', required: false, help: '' }],
        credential: true,
        credential_help: 'An API key',
      },
    ],
    connections: [{ id: 'hints', plugin: 'ably', settings: {}, credential: 'stored', bindings: [] }],
    bindings: [],
    sources_available: [{ source: CODE, kind: 'code', label: 'app', repository: 'owner/app' }],
    health: { connections: { hints: { state: 'idle' } }, sources: {} },
    ...overrides,
  };
}

function fixture(overrides: Partial<RemoteChangeTransport> = {}) {
  const calls: unknown[][] = [];
  const record =
    <T>(name: string, reply: T) =>
    (...args: unknown[]) => {
      calls.push([name, ...args]);
      return Promise.resolve(reply);
    };
  const remoteChange = vi.fn<RemoteChangeTransport['remoteChange']>(() => Promise.resolve(answer()));
  const transport: RemoteChangeTransport = {
    remoteChange,
    putRemoteChangeConnection: record('put', { change: 'created', connection: 'hints' } as const),
    removeRemoteChangeConnection: record('remove', { change: 'removed' } as const),
    putRemoteChangeCredential: record('credential', { change: 'created' } as const),
    testRemoteChangeConnection: record('test', { connection: 'hints', ok: true }),
    bindRemoteChange: record('bind', { change: 'created' } as const),
    unbindRemoteChange: record('unbind', { change: 'removed' } as const),
    ...overrides,
  };
  const notices: string[] = [];
  const confirm = vi.fn(() => Promise.resolve(true));
  let current: { id: string } | undefined = { id: 'p1' };
  const controller = createRemoteChangeSettings({
    project: () => current,
    transport: () => transport,
    confirm,
    notify: (message) => notices.push(message),
  });
  return {
    controller,
    remoteChange,
    calls,
    notices,
    confirm,
    switchTo: (id?: string) => {
      current = id ? { id } : undefined;
    },
  };
}

const form = (entries: Record<string, string>) => {
  const data = new FormData();
  for (const [key, value] of Object.entries(entries)) data.set(key, value);
  return data;
};

describe('HS2-9DHKTF Settings › Remote changes controller', () => {
  it('loads, keeps only the newest read, and keeps the last list when a read fails', async () => {
    const { controller, remoteChange } = fixture();
    await controller.refresh();
    expect(controller.view('p1').list?.connections[0]?.id).toBe('hints');
    expect(controller.view('p1').health).toEqual(answer().health);
    let fail!: (reason: Error) => void;
    remoteChange.mockImplementationOnce(
      () =>
        new Promise((_resolve, reject) => {
          fail = reject;
        }),
    );
    const stale = controller.refresh();
    await controller.refresh();
    fail(new Error('late'));
    await stale;
    expect(controller.view('p1').error).toBeUndefined();
    remoteChange.mockRejectedValueOnce(new Error('unreachable'));
    await controller.refresh();
    expect(controller.view('p1')).toMatchObject({ error: 'unreachable', failed: 'read' });
    expect(controller.view('p1').list).toBeDefined();
    await controller.retry();
    expect(controller.view('p1').error).toBeUndefined();
  });

  it('follows pushed health, ignores a malformed value, and rereads on reset', async () => {
    const { controller } = fixture();
    await controller.refresh();
    let deliver!: (frame: { data: unknown }) => void;
    let reset!: () => void;
    const unsubscribe = vi.fn();
    const subscribe = vi.fn(
      (_topic: string, handlers: { onLatest?: (frame: { data: unknown }) => void; onReset?: () => void }) => {
        deliver = handlers.onLatest!;
        reset = handlers.onReset!;
        return unsubscribe;
      },
    );
    const onReset = vi.fn();
    const stop = controller.followHealth('p1', { subscribe }, onReset);
    expect(subscribe.mock.calls[0]?.[0]).toBe('remote-change-health');
    deliver({
      data: { connections: { hints: { state: 'connected', since_ms: 5 } }, sources: { [CODE]: { last_event_ms: 9 } } },
    });
    expect(controller.view('p1').health?.connections.hints?.state).toBe('connected');
    expect(controller.view('p1').health?.sources[CODE]?.last_event_ms).toBe(9);
    deliver({ data: { connections: 'broken' } });
    expect(controller.view('p1').health?.connections.hints?.state).toBe('connected');
    reset();
    expect(onReset).toHaveBeenCalledTimes(1);
    stop();
    expect(unsubscribe).toHaveBeenCalledTimes(1);
  });

  it('tests, unbinds and removes through the row actions and rereads after each', async () => {
    const { controller, calls, notices, confirm, remoteChange } = fixture();
    await controller.refresh();
    await controller.test('hints');
    expect(controller.view('p1').tests?.hints?.ok).toBe(true);
    await controller.unbind({ source: CODE, connection: 'hints', channel: 'code' });
    confirm.mockResolvedValueOnce(false);
    expect(await controller.remove('hints')).toBe(false);
    expect(await controller.remove('hints')).toBe(true);
    expect(controller.view('p1').tests?.hints).toBeUndefined();
    expect(calls).toEqual([
      ['test', 'p1', 'hints'],
      ['unbind', 'p1', { source: CODE, connection: 'hints', channel: 'code' }],
      ['remove', 'p1', 'hints'],
    ]);
    expect(notices).toEqual(['Tested hints.', 'Code repository (app) no longer listens on code.', 'Removed hints.']);
    expect(remoteChange).toHaveBeenCalledTimes(4);
    expect(controller.view('p1').busy).toEqual([]);
  });

  it('reports a refused row action on the page and ignores a second click while busy', async () => {
    let release!: () => void;
    const { controller, notices } = fixture({
      removeRemoteChangeConnection: () =>
        new Promise((_resolve, reject) => {
          release = () => {
            reject(new Error("conflict: connection 'hints' is still bound"));
          };
        }),
    });
    await controller.refresh();
    const first = controller.remove('hints');
    await vi.waitFor(() => {
      expect(controller.view('p1').busy).toEqual(['connection:hints']);
    });
    await controller.test('hints');
    release();
    expect(await first).toBe(false);
    expect(controller.view('p1')).toMatchObject({ failed: 'write', busy: [] });
    expect(controller.view('p1').error).toContain('still bound');
    expect(notices.at(-1)).toContain('still bound');
  });

  it('adds a connection with its credential, which never reaches the dialog state', async () => {
    const { controller, calls, notices } = fixture();
    await controller.refresh();
    controller.open('add');
    expect(controller.dialog.value).toMatchObject({ kind: 'add', session: 1 });
    controller.changeDraft(form({ 'remote-change-plugin': 'ably', 'remote-change-id': 'typed' }));
    expect(controller.dialog.value?.draft.id).toBe('typed');
    await controller.submit(
      form({
        'remote-change-id': 'hints',
        'remote-change-plugin': 'ably',
        'remote-change-setting-endpoint': 'wss://e',
        [REMOTE_CHANGE_CREDENTIAL_FIELD]: `${CREDENTIAL}\n`,
      }),
    );
    expect(controller.dialog.value).toBeUndefined();
    expect(calls).toEqual([
      ['put', 'p1', 'hints', { plugin: 'ably', settings: { endpoint: 'wss://e' } }],
      ['credential', 'p1', 'hints', CREDENTIAL],
    ]);
    expect(notices).toEqual(['Saved hints and its credential.']);
    expect(JSON.stringify(controller.views.value)).not.toContain(CREDENTIAL);
  });

  it('keeps an Add Connection open with the refusal when the credential write fails', async () => {
    const { controller, remoteChange } = fixture({
      putRemoteChangeConnection: () => Promise.resolve({ change: 'unchanged' }),
      putRemoteChangeCredential: () => Promise.reject(new Error('backend_unreachable: OS credential store')),
    });
    await controller.refresh();
    controller.open('add');
    await controller.submit(
      form({
        'remote-change-id': 'hints',
        'remote-change-plugin': 'ably',
        [REMOTE_CHANGE_CREDENTIAL_FIELD]: CREDENTIAL,
      }),
    );
    expect(controller.dialog.value).toMatchObject({ busy: false, error: 'backend_unreachable: OS credential store' });
    expect(JSON.stringify(controller.dialog.value)).not.toContain(CREDENTIAL);
    // The connection may exist now, so the page rereads.
    expect(remoteChange).toHaveBeenCalledTimes(2);
  });

  it('names an unchanged add, refuses an invalid draft locally, and stores or replaces a credential', async () => {
    const { controller, calls, notices } = fixture({
      putRemoteChangeConnection: () => Promise.resolve({ change: 'unchanged' }),
    });
    await controller.refresh();
    controller.open('add');
    await controller.submit(form({ 'remote-change-id': 'Not Valid', 'remote-change-plugin': 'ably' }));
    expect(controller.dialog.value?.error).toContain('An ID');
    await controller.submit(form({ 'remote-change-id': 'hints', 'remote-change-plugin': 'ably' }));
    expect(notices).toEqual(['hints is unchanged.']);

    controller.open('credential', 'hints');
    expect(controller.dialog.value).toMatchObject({ kind: 'credential', connection: 'hints', replacing: true });
    await controller.submit(form({ [REMOTE_CHANGE_CREDENTIAL_FIELD]: '' }));
    expect(controller.dialog.value?.error).toBe('Paste the credential.');
    await controller.submit(form({ [REMOTE_CHANGE_CREDENTIAL_FIELD]: CREDENTIAL }));
    expect(controller.dialog.value).toBeUndefined();
    expect(calls).toEqual([['credential', 'p1', 'hints', CREDENTIAL]]);
    expect(notices.at(-1)).toBe('Stored the credential for hints.');
  });

  it('binds a source with the suggested repository and default refs', async () => {
    const { controller, calls, notices } = fixture({
      bindRemoteChange: (_project, write) => {
        calls.push(['bind', write]);
        return Promise.resolve({ change: 'unchanged' });
      },
    });
    await controller.refresh();
    controller.open('bind');
    expect(controller.dialog.value?.draft).toMatchObject({
      source: CODE,
      connection: 'hints',
      repository: 'owner/app',
    });
    await controller.submit(form({ 'remote-change-channel': '' }));
    expect(controller.dialog.value?.error).toContain('channel');
    await controller.submit(form({ 'remote-change-channel': 'code' }));
    expect(calls).toEqual([
      ['bind', { source: CODE, connection: 'hints', channel: 'code', repository: 'owner/app', refs: ['refs/heads/*'] }],
    ]);
    expect(notices).toEqual(['That binding is unchanged.']);
  });

  it('closes on cancel unless a write is running, and ignores a submit for another project', async () => {
    let release!: () => void;
    const { controller, switchTo, calls } = fixture({
      putRemoteChangeCredential: () =>
        new Promise((resolve) => {
          release = () => {
            resolve({ change: 'updated' });
          };
        }),
    });
    await controller.refresh();
    controller.open('credential', 'hints');
    const pending = controller.submit(form({ [REMOTE_CHANGE_CREDENTIAL_FIELD]: CREDENTIAL }));
    controller.cancel();
    expect(controller.dialog.value?.busy).toBe(true);
    controller.changeDraft(form({ 'remote-change-plugin': 'x' }));
    expect(controller.dialog.value?.draft.plugin).toBe('ably');
    release();
    await pending;
    expect(controller.dialog.value).toBeUndefined();

    controller.open('bind');
    switchTo('p2');
    await controller.submit(form({ 'remote-change-channel': 'code' }));
    expect(calls).toEqual([]);
    controller.cancel();
    expect(controller.dialog.value).toBeUndefined();
    switchTo(undefined);
    controller.open('add');
    expect(controller.dialog.value).toBeUndefined();
    await controller.refresh();
    await controller.test('hints');
    controller.reset();
    expect(controller.views.value).toEqual({});
  });
});
