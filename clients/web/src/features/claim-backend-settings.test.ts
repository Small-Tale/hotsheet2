import { describe, expect, it, vi } from 'vitest';

import type { ClaimBackendList } from '../claim-backends-response-schema';
import { type ClaimBackendTransport, createClaimBackendSettings } from './claim-backend-settings';

const EMPTY: ClaimBackendList = {
  scopes: [
    { scope: 'machine', configurations: [], namespaces: [], sources: [] },
    { scope: 'project', configurations: [], namespaces: [], sources: [] },
  ],
  sources_available: [{ source: 'store:abc', provider: 'git', connection_id: 'c1', shared: true }],
};

function fixture(overrides: Partial<ClaimBackendTransport> = {}) {
  const calls: unknown[][] = [];
  const record =
    <T>(name: string, answer: T) =>
    (...args: unknown[]) => {
      calls.push([name, ...args]);
      return Promise.resolve(answer);
    };
  const claimBackends = vi.fn<ClaimBackendTransport['claimBackends']>(() => Promise.resolve(EMPTY));
  const transport: ClaimBackendTransport = {
    claimBackends,
    putClaimBackend: record('put', {
      change: 'created',
      configuration: {
        scope: 'project',
        id: 'team',
        kind: 'git_ref',
        settings: {},
        credential: null,
        offline: 'fail_closed',
        bindings: [],
      },
      key: null,
      plugin: null,
      next_steps: ['store the token'],
    } as const),
    removeClaimBackend: record('remove', { change: 'removed' } as const),
    testClaimBackend: record('test', { configuration: 'team', kind: 'git_ref', ok: true, reachable: true } as const),
    claimBackendKey: record('key', { change: 'created' } as const),
    bindClaimNamespace: record('bindNamespace', { change: 'created' } as const),
    unbindClaimNamespace: record('unbindNamespace', { change: 'removed' } as const),
    bindClaimSource: record('bindSource', { change: 'created', configuration: 'team' } as const),
    unbindClaimSource: record('unbindSource', { change: 'removed' } as const),
    ...overrides,
  };
  const notices: string[] = [];
  const confirm = vi.fn(() => Promise.resolve(true));
  const controller = createClaimBackendSettings({
    project: () => ({ id: 'p1' }),
    transport: () => transport,
    confirm,
    notify: (message) => notices.push(message),
  });
  return { controller, claimBackends, calls, notices, confirm };
}

const form = (entries: Record<string, string>) => {
  const data = new FormData();
  for (const [key, value] of Object.entries(entries)) data.set(key, value);
  return data;
};

describe('HS2-VXGJTD Settings › Claim backends controller', () => {
  it('loads, keeps only the newest read, and reports a read failure with the last list', async () => {
    const { controller, claimBackends } = fixture();
    await controller.refresh();
    expect(controller.view('p1').list).toEqual(EMPTY);
    let fail!: (reason: Error) => void;
    claimBackends.mockImplementationOnce(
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
    claimBackends.mockRejectedValueOnce(new Error('offline'));
    await controller.refresh();
    expect(controller.view('p1')).toMatchObject({ list: EMPTY, error: 'offline', failed: 'read' });
    await controller.retry();
    expect(controller.view('p1').error).toBeUndefined();
  });

  it('adds a backend only on submit, then closes, rereads and shows what is left to do', async () => {
    const { controller, calls, notices, claimBackends } = fixture();
    controller.open('add');
    // Typing and kind changes write nothing (HS2-RE1PS6).
    controller.changeDraft(form({ 'claim-backend-id': 'team', 'claim-backend-kind': 'git-ref' }));
    expect(controller.dialog.value?.draft).toMatchObject({ id: 'team', kind: 'git-ref' });
    expect(calls).toEqual([]);
    await controller.submit(
      form({
        'claim-backend-scope': 'project',
        'claim-backend-id': 'team',
        'claim-backend-kind': 'git-ref',
        'claim-backend-setting-remote': 'origin',
        'claim-backend-key': 'none',
        'claim-backend-offline': 'provisional',
      }),
    );
    expect(calls).toEqual([
      [
        'put',
        'p1',
        'project',
        'team',
        { kind: 'git-ref', settings: { remote: 'origin' }, credential: false, offline: 'provisional' },
      ],
    ]);
    expect(controller.dialog.value).toBeUndefined();
    expect(notices).toEqual(['Saved team.']);
    expect(controller.view('p1').nextSteps).toEqual(['store the token']);
    expect(claimBackends).toHaveBeenCalled();
  });

  it('keeps the dialog and its fields with the check’s or the server’s refusal', async () => {
    const { controller, calls } = fixture({
      bindClaimNamespace: () => Promise.reject(new Error('not_found: no configuration')),
    });
    controller.open('add');
    await controller.submit(form({ 'claim-backend-id': 'Bad Id', 'claim-backend-kind': 'local' }));
    expect(controller.dialog.value?.error).toContain('An ID is');
    expect(calls).toEqual([]);
    controller.open('bind-namespace');
    await controller.submit(
      form({
        'claim-backend-scope': 'machine',
        'claim-backend-namespace': 'builds',
        'claim-backend-target': 'backend:x',
      }),
    );
    expect(controller.dialog.value).toMatchObject({
      kind: 'bind-namespace',
      busy: false,
      error: 'not_found: no configuration',
      draft: { scope: 'machine', namespace: 'builds', target: 'backend:x' },
    });
    controller.cancel();
    expect(controller.dialog.value).toBeUndefined();
  });

  it('binds a source to a backend or to the same backend as another source', async () => {
    const { controller, calls } = fixture();
    controller.open('bind-source');
    await controller.submit(form({ 'claim-backend-source': 'conn-2', 'claim-backend-target': 'like:store:abc' }));
    controller.open('bind-source');
    await controller.submit(form({ 'claim-backend-source': 'conn-3', 'claim-backend-target': 'backend:team' }));
    expect(calls).toEqual([
      ['bindSource', 'p1', 'project', 'conn-2', { like: 'store:abc' }],
      ['bindSource', 'p1', 'project', 'conn-3', { configuration: 'team' }],
    ]);
  });

  it('imports a key from the form without keeping it anywhere', async () => {
    const { controller, calls } = fixture();
    controller.open('import-key', 'team');
    await controller.submit(form({ 'claim-backend-key-value': '' }));
    expect(controller.dialog.value?.error).toContain('Paste the key');
    await controller.submit(form({ 'claim-backend-key-value': ' synthetic-key ' }));
    expect(calls).toEqual([['key', 'p1', 'team', 'synthetic-key']]);
    expect(controller.dialog.value).toBeUndefined();
    expect(JSON.stringify(controller.views.value)).not.toContain('synthetic-key');
  });

  it('runs row actions, records test answers, confirms removal, and surfaces refusals', async () => {
    const { controller, calls, confirm, notices } = fixture({
      unbindClaimSource: () => Promise.reject(new Error('storage: disk full')),
    });
    await controller.test('team');
    expect(controller.view('p1').tests?.team?.ok).toBe(true);
    await controller.generateKey('team');
    await controller.unbindNamespace('machine', 'builds');
    confirm.mockResolvedValueOnce(false);
    expect(await controller.remove('project', 'team')).toBe(false);
    expect(await controller.remove('machine', 'team')).toBe(true);
    expect(calls).toEqual([
      ['test', 'p1', 'team'],
      ['key', 'p1', 'team'],
      ['unbindNamespace', 'p1', 'machine', 'builds'],
      ['remove', 'p1', 'machine', 'team'],
    ]);
    await controller.unbindSource('project', 'conn-1');
    expect(controller.view('p1')).toMatchObject({ error: 'storage: disk full', failed: 'write', busy: [] });
    expect(notices.at(-1)).toBe('storage: disk full');
    controller.reset();
    expect(controller.views.value).toEqual({});
  });
});
