import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Checkout } from './api';
import {
  changePollSessionHeaders,
  createDevApp,
  forwardsRemoteAuthPath,
  remoteAuthOpenPath,
  remoteRouteKind,
  remoteSessionExemptPath,
  remoteSessionFailureCode,
  remoteSessionGrants,
} from './dev-server';
import { createLocalHostApp } from './local-host';
import type { MigrationJobApi } from './migration-job-bridge';
import { openRegisteredProject, type ProjectSession, UnregisteredRemoteProjectError } from './project-bridge';
import { defined } from './test-defined';

afterEach(() => vi.unstubAllEnvs());

describe('HS2-7DBJMS remote browser boundary', () => {
  it('denies unauthenticated project access and every local-only bridge route', async () => {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const app = createDevApp();
    expect((await app.request('/__hotsheet/checkouts')).status).toBe(401);
    expect((await app.request('/__hotsheet/project-api/synthetic/tickets')).status).toBe(401);
    expect((await app.request('/__hotsheet/folders/choose', { method: 'POST' })).status).toBe(404);
    for (const path of ['/__hotsheet/remotes/bundle/choose', '/__hotsheet/remotes/bundle/selection/register'])
      expect((await app.request(path, { method: 'POST' })).status).toBe(404);
    // Device management needs a session first, then its admin grant (HS2-DXM0YN).
    expect((await app.request('/__hotsheet/remote-auth/owner')).status).toBe(401);
    expect(
      (
        await app.request('/__hotsheet/project-api/synthetic/tickets', {
          headers: { 'x-hotsheet-secret': 'spoofed' },
        })
      ).status,
    ).toBe(401);
  });

  it('keeps production desktop storage out of remote mode', async () => {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const app = createLocalHostApp('/nonexistent-synthetic-dist', createDevApp(), '/nonexistent-synthetic-storage');
    expect((await app.request('/__hotsheet/desktop-storage')).status).toBe(404);
  });
});

describe('HS2-3HC9HT remote project open', () => {
  const checkouts: Checkout[] = [
    { id: 'synthetic-a1b2', root: '/synthetic/registered', alias: 'registered', stores: ['/synthetic/store'] },
  ];
  const session = (root: string) => ({ id: 'synthetic-a1b2', root }) as unknown as ProjectSession;
  function opener() {
    const open = vi.fn<(root: string, store: string | undefined) => Promise<ProjectSession>>(async (root) =>
      session(root),
    );
    const linked = vi.fn<(root: string) => Promise<string | undefined>>(async () => '/synthetic/linked-store');
    return {
      open,
      linked,
      run: (root: string) => openRegisteredProject(root, async () => checkouts, open, linked),
    };
  }

  it('opens a registered checkout by root or id with its own linked store', async () => {
    for (const wanted of ['/synthetic/registered', ' synthetic-a1b2 ']) {
      const { open, linked, run } = opener();
      expect(await run(wanted)).toEqual(session('/synthetic/registered'));
      expect(linked).toHaveBeenCalledWith('/synthetic/registered');
      expect(open).toHaveBeenCalledWith('/synthetic/registered', '/synthetic/linked-store');
    }
  });

  it('refuses an unregistered or empty root without opening anything', async () => {
    for (const wanted of ['/synthetic/elsewhere', '/synthetic', '', '   ']) {
      const { open, run } = opener();
      await expect(run(wanted)).rejects.toBeInstanceOf(UnregisteredRemoteProjectError);
      expect(open).not.toHaveBeenCalled();
    }
  });

  function bridge(
    openRemote: (root: string) => Promise<unknown>,
    checkRemoteSession?: (headers: Headers) => Promise<Response>,
  ) {
    // Every injectable between `dev` and `openRemote` keeps its default.
    const defaults = Array.from({ length: 10 }, () => undefined) as [
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
    ];
    return createDevApp(true, ...defaults, openRemote, checkRemoteSession);
  }
  const post = (app: ReturnType<typeof createDevApp>, body: string) =>
    app.request('/__hotsheet/remote/projects/open', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body,
    });

  it('answers 201 for a registered root, 403 for an unregistered one, and 400 for a malformed body', async () => {
    const app = bridge(async (root) => {
      if (root !== '/synthetic/registered') throw new UnregisteredRemoteProjectError();
      return { id: 'synthetic-a1b2', root };
    });
    const opened = await post(app, JSON.stringify({ root: '/synthetic/registered' }));
    expect(opened.status).toBe(201);
    expect(await opened.json()).toEqual({ id: 'synthetic-a1b2', root: '/synthetic/registered' });
    const refused = await post(app, JSON.stringify({ root: '/synthetic/elsewhere' }));
    expect(refused.status).toBe(403);
    expect(await refused.json()).toEqual({ error: new UnregisteredRemoteProjectError().message });
    for (const body of ['not json', '{}', JSON.stringify({ root: 7 }), JSON.stringify({ root: ' ' })])
      expect((await post(app, body)).status).toBe(400);
  });

  it('requires a remote session and keeps the local open route off the remote allowlist', async () => {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const openRemote = vi.fn(async () => ({}));
    // A live session without the local grant (HS2-85W6BE).
    const app = bridge(openRemote, async () =>
      Response.json({ origin: 'http://localhost', admin: true, local: false }),
    );
    expect((await post(app, JSON.stringify({ root: '/synthetic/registered' }))).status).toBe(401);
    const local = await app.request('/__hotsheet/projects/open', {
      method: 'POST',
      headers: { 'content-type': 'application/json', cookie: 'hs2_remote=synthetic' },
      body: JSON.stringify({ root: '/synthetic/registered' }),
    });
    expect(local.status).toBe(404);
    expect(openRemote).not.toHaveBeenCalled();
  });
});

describe('HS2-CD8YNK remote writes behind a TLS-terminating proxy', () => {
  const PAIRED = 'https://synthetic-host.example.ts.net';
  // Tailscale Serve hands the host a plain-HTTP request for the browser's https page.
  const PROXIED = 'http://synthetic-host.example.ts.net/__hotsheet/remote/projects/open';
  const session = (device: unknown, ok = true) =>
    vi.fn<(headers: Headers) => Promise<Response>>(async () =>
      ok ? Response.json(device) : Response.json({ error: 'no' }, { status: 401 }),
    );
  function app(check: (headers: Headers) => Promise<Response>) {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const openRemote = vi.fn<(root: string) => Promise<unknown>>(async () => ({ id: 'synthetic' }));
    const defaults = Array.from({ length: 10 }, () => undefined) as [
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
    ];
    return { openRemote, app: createDevApp(true, ...defaults, openRemote, check) };
  }
  const post = (target: ReturnType<typeof createDevApp>, headers: Record<string, string>) =>
    target.request(PROXIED, {
      method: 'POST',
      headers: { 'content-type': 'application/json', ...headers },
      body: JSON.stringify({ root: '/synthetic/registered' }),
    });
  const cookie = 'hs2_remote=synthetic-session; hs2_remote_csrf=synthetic-csrf';

  it('accepts the paired https origin although the proxied request URL is http', async () => {
    const { app: target, openRemote } = app(session({ id: 'device', origin: PAIRED }));
    const response = await post(target, { cookie, origin: PAIRED });
    expect(response.status).toBe(201);
    expect(openRemote).toHaveBeenCalledWith('/synthetic/registered');
  });

  it('refuses a write whose origin, CSRF cookie, or paired origin is missing or different', async () => {
    for (const [reason, check, headers] of [
      ['foreign origin', session({ origin: PAIRED }), { cookie, origin: 'https://foreign.example' }],
      ['request-URL origin', session({ origin: PAIRED }), { cookie, origin: 'http://synthetic-host.example.ts.net' }],
      ['no origin', session({ origin: PAIRED }), { cookie }],
      ['no CSRF cookie', session({ origin: PAIRED }), { cookie: 'hs2_remote=synthetic-session', origin: PAIRED }],
      ['no paired origin', session({ id: 'device' }), { cookie, origin: PAIRED }],
    ] as const) {
      const { app: target, openRemote } = app(check);
      expect((await post(target, headers)).status, reason).toBe(403);
      expect(openRemote, reason).not.toHaveBeenCalled();
    }
  });

  it('requires a live session before any origin check', async () => {
    const { app: target, openRemote } = app(session({}, false));
    expect((await post(target, { cookie, origin: PAIRED })).status).toBe(401);
    expect(openRemote).not.toHaveBeenCalled();
  });
});

describe('HS2-ZVSMTZ remote change-poll multiplexer', () => {
  const PAIRED = 'https://synthetic-host.example.ts.net';
  const cookie = 'hs2_remote=synthetic-session; hs2_remote_csrf=synthetic-csrf';
  function app(ok = true) {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const forward = vi.fn<(project: string, path: string, signal: AbortSignal, browser: Headers) => Promise<Response>>(
      async () => Response.json({ events: [], cursor: 3 }),
    );
    const check = vi.fn<(headers: Headers) => Promise<Response>>(async () =>
      ok ? Response.json({ origin: PAIRED }) : Response.json({ error: 'no' }, { status: 401 }),
    );
    const defaults = Array.from({ length: 9 }, () => undefined) as [
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
    ];
    return { forward, app: createDevApp(true, ...defaults, forward, undefined, check) };
  }
  const poll = (target: ReturnType<typeof createDevApp>, headers: Record<string, string>) =>
    target.request('http://synthetic-host.example.ts.net/__hotsheet/change-mux/poll', {
      method: 'POST',
      headers: { 'content-type': 'application/json', ...headers },
      body: JSON.stringify({
        version: 1,
        client: 'synthetic-client',
        polls: [{ project: 'synthetic-a1b2', timeout_ms: 0 }],
      }),
    });

  it('forwards each upstream poll with the browser session cookie only', async () => {
    const { app: target, forward } = app();
    const response = await poll(target, { cookie, origin: PAIRED, 'x-hotsheet-secret': 'spoofed' });
    expect(response.status).toBe(200);
    expect(await response.json()).toMatchObject({ results: [{ project: 'synthetic-a1b2', status: 200 }] });
    expect(forward).toHaveBeenCalledTimes(1);
    const browser = defined(forward.mock.calls[0])[3];
    expect(changePollSessionHeaders(browser).get('cookie')).toBe(cookie);
    expect([...changePollSessionHeaders(browser).keys()]).toEqual(['cookie']);
  });

  it('refuses an unauthenticated, revoked, or cross-origin multiplexed poll', async () => {
    for (const [reason, ok, headers, status] of [
      ['no cookie', true, { origin: PAIRED }, 401],
      ['revoked session', false, { cookie, origin: PAIRED }, 401],
      ['foreign origin', true, { cookie, origin: 'https://foreign.example' }, 403],
    ] as const) {
      const { app: target, forward } = app(ok);
      expect((await poll(target, headers)).status, reason).toBe(status);
      expect(forward, reason).not.toHaveBeenCalled();
    }
  });

  it('builds no session headers for a browser without a cookie', () => {
    expect([...changePollSessionHeaders(new Headers({ origin: PAIRED })).keys()]).toEqual([]);
  });
});

describe('HS2-9FWETT remote HS1 migration status', () => {
  const registered: Checkout[] = [
    { id: 'synthetic-a1b2', root: '/synthetic/registered', alias: 'registered', stores: [] },
  ];
  function app(remote: boolean) {
    if (remote) vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const watch = vi.fn<MigrationJobApi['watch']>(async () => undefined);
    const jobs: MigrationJobApi = { start: vi.fn(), watch };
    const check = vi.fn<(headers: Headers) => Promise<Response>>(async () =>
      Response.json({ origin: 'https://synthetic-host.example.ts.net' }),
    );
    const before = Array.from({ length: 6 }, () => undefined) as [
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
    ];
    return {
      watch,
      app: createDevApp(true, ...before, async () => registered, jobs, undefined, undefined, undefined, check),
    };
  }
  const get = (target: ReturnType<typeof createDevApp>, root: string, headers: Record<string, string> = {}) =>
    target.request(`/__hotsheet/remote/projects/migration-jobs?root=${encodeURIComponent(root)}&after=2`, { headers });

  it('reads status only for a registered checkout', async () => {
    const { app: target, watch } = app(false);
    const read = await get(target, '/synthetic/registered');
    expect(read.status).toBe(200);
    expect(watch).toHaveBeenCalledWith('/synthetic/registered', 2, expect.any(AbortSignal));
    expect((await get(target, '/synthetic/elsewhere')).status).toBe(403);
    expect(watch).toHaveBeenCalledTimes(1);
  });

  it('is on the remote allowlist for a live session while the local status and start routes are not', async () => {
    const { app: target, watch } = app(true);
    const cookie = 'hs2_remote=synthetic-session';
    expect((await get(target, '/synthetic/registered')).status).toBe(401);
    expect((await get(target, '/synthetic/registered', { cookie })).status).toBe(200);
    expect(
      (
        await target.request('/__hotsheet/projects/migration-jobs?root=%2Fsynthetic%2Fregistered', {
          headers: { cookie },
        })
      ).status,
    ).toBe(404);
    expect(
      (await target.request('/__hotsheet/projects/migration-jobs', { method: 'POST', headers: { cookie } })).status,
    ).toBe(404);
    expect(watch).toHaveBeenCalledTimes(1);
  });
});

describe('HS2-85W6BE / HS2-DXM0YN session grants on a remote-mode bridge', () => {
  const ORIGIN = 'http://127.0.0.1:4175';
  const cookie = 'hs2_remote_session=synthetic-session; hs2_remote_csrf=synthetic-csrf';
  const grants = (device: Record<string, unknown>, ok = true) =>
    vi.fn<(headers: Headers) => Promise<Response>>(async () =>
      ok ? Response.json({ origin: ORIGIN, ...device }) : Response.json({ error: 'no' }, { status: 401 }),
    );
  function app(check: (headers: Headers) => Promise<Response>) {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const chooseFolder = vi.fn<() => Promise<string | undefined>>(async () => '/synthetic/chosen');
    // `chooseFolder` is the third injectable; the nine after it and `openRemote` keep their defaults.
    const defaults = Array.from({ length: 8 }, () => undefined) as [
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
    ];
    return { chooseFolder, app: createDevApp(true, undefined, chooseFolder, ...defaults, undefined, check) };
  }
  const choose = (target: ReturnType<typeof createDevApp>, headers: Record<string, string>) =>
    target.request(`${ORIGIN}/__hotsheet/folders/choose`, { method: 'POST', headers });

  it('classifies routes by the grant they need', () => {
    expect(remoteRouteKind('/__hotsheet/remote-auth/owner')).toBe('management');
    expect(remoteRouteKind('/__hotsheet/remote-auth/owner/changes')).toBe('management');
    for (const path of [
      '/__hotsheet/checkouts',
      '/__hotsheet/remote/projects/open',
      '/__hotsheet/project-api/synthetic/tickets',
      '/__hotsheet/remote-auth/me',
    ])
      expect(remoteRouteKind(path), path).toBe('session');
    for (const path of [
      '/__hotsheet/folders/choose',
      '/__hotsheet/projects/open',
      '/__hotsheet/projects/setup-git',
      // HS2-R806FZ: listing and removing registered projects needs the local grant.
      '/__hotsheet/registered-projects',
      '/__hotsheet/registered-projects/web-1',
    ])
      expect(remoteRouteKind(path), path).toBe('host');
  });

  it('reads only literal true grants from the session answer', () => {
    expect(remoteSessionGrants({ origin: ORIGIN, admin: true, local: true })).toEqual({
      origin: ORIGIN,
      admin: true,
      local: true,
    });
    expect(remoteSessionGrants({ admin: 'true', local: 1 })).toEqual({ admin: false, local: false });
    expect(remoteSessionGrants(undefined)).toEqual({ admin: false, local: false });
  });

  it('opens the folder chooser only for a session with the local grant, whatever the hostname', async () => {
    const headers = { cookie, origin: ORIGIN };
    for (const [reason, check, status] of [
      ['no session', grants({ local: true }, false), 404],
      ['plain session', grants({}), 404],
      ['admin without local', grants({ admin: true }), 404],
      ['local grant', grants({ local: true }), 200],
    ] as const) {
      const { app: target, chooseFolder } = app(check);
      const response = await choose(target, headers);
      expect(response.status, reason).toBe(status);
      expect(chooseFolder, reason).toHaveBeenCalledTimes(status === 200 ? 1 : 0);
    }
    // A host-trusted session still proves its paired Origin and CSRF token on every change.
    for (const [reason, headers] of [
      ['no origin', { cookie }],
      ['foreign origin', { cookie, origin: 'https://foreign.example' }],
      ['no CSRF cookie', { cookie: 'hs2_remote_session=synthetic-session', origin: ORIGIN }],
    ] as const) {
      const { app: target, chooseFolder } = app(grants({ local: true }));
      expect((await choose(target, headers)).status, reason).toBe(403);
      expect(chooseFolder, reason).not.toHaveBeenCalled();
    }
    // Without a cookie, a host route stays hidden and the session check never runs.
    const check = grants({ local: true });
    const { app: target } = app(check);
    expect((await choose(target, { origin: ORIGIN })).status).toBe(404);
    expect(check).not.toHaveBeenCalled();
  });

  it('HS2-F04J42 admits only a local-grant session to a cross-server tab and its change polls', async () => {
    const remote = encodeURIComponent('remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:synthetic');
    expect(remoteRouteKind(`/__hotsheet/project-api/${remote}/tickets`)).toBe('host');
    expect(remoteRouteKind('/__hotsheet/project-api/remote:01ARZ3NDEKTSV4RRFFQ69G5FAV:synthetic/tickets')).toBe('host');
    expect(remoteRouteKind('/__hotsheet/project-api/local-checkout/tickets')).toBe('session');
    function target(device: Record<string, unknown>) {
      vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
      const forward = vi.fn<(project: string) => Promise<Response>>(async () => Response.json({ events: [] }));
      const defaults = Array.from({ length: 7 }, () => undefined) as [
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
        undefined,
      ];
      const bridge = createDevApp(true, undefined, undefined, ...defaults, forward, undefined, grants(device));
      return { bridge, forward };
    }
    // Plain and admin-only sessions never reach the host owner's peer credentials.
    for (const device of [{}, { admin: true }]) {
      const { bridge, forward } = target(device);
      const tab = await bridge.request(`${ORIGIN}/__hotsheet/project-api/${remote}/tickets`, { headers: { cookie } });
      expect(tab.status).toBe(404);
      expect(await tab.text()).not.toContain('Project session is not open');
      const muxed = await bridge.request(`${ORIGIN}/__hotsheet/change-mux/poll`, {
        method: 'POST',
        headers: { cookie, origin: ORIGIN, 'content-type': 'application/json' },
        body: JSON.stringify({
          version: 1,
          client: 'tab',
          polls: [
            { project: decodeURIComponent(remote), timeout_ms: 0 },
            { project: 'local-checkout', timeout_ms: 0 },
          ],
        }),
      });
      expect(muxed.status).toBe(200);
      const { results } = (await muxed.json()) as { results: Array<{ project: string; status: number }> };
      expect(results.map((result) => [result.project, result.status])).toEqual([
        [decodeURIComponent(remote), 404],
        ['local-checkout', 200],
      ]);
      expect(forward.mock.calls.map(([project]) => project)).toEqual(['local-checkout']);
    }
    // The local grant reaches the tab (no session is open here, so the proxy itself answers).
    const { bridge, forward } = target({ local: true });
    const tab = await bridge.request(`${ORIGIN}/__hotsheet/project-api/${remote}/tickets`, { headers: { cookie } });
    expect(tab.status).toBe(404);
    expect(await tab.json()).toEqual({ error: 'Project session is not open.' });
    const muxed = await bridge.request(`${ORIGIN}/__hotsheet/change-mux/poll`, {
      method: 'POST',
      headers: { cookie, origin: ORIGIN, 'content-type': 'application/json' },
      body: JSON.stringify({
        version: 1,
        client: 'tab',
        polls: [{ project: decodeURIComponent(remote), timeout_ms: 0 }],
      }),
    });
    expect(muxed.status).toBe(200);
    expect(forward.mock.calls.map(([project]) => project)).toEqual([decodeURIComponent(remote)]);
  });

  it('HS2-HBM3JN admits only a local-grant session to the cross-server desktop registry', async () => {
    for (const path of [
      '/__hotsheet/remotes',
      '/__hotsheet/remotes/pair',
      '/__hotsheet/remotes/bundle/choose',
      '/__hotsheet/remotes/bundle/synthetic/register',
      '/__hotsheet/remotes/synthetic/checkouts',
    ])
      expect(remoteRouteKind(path), path).toBe('host');
    // An address with a path fails before any network or CLI call, so the bridge answers with
    // its own readable JSON error. Before HS2-HBM3JN every remotes route was a plain-text 404 here.
    const pair = (target: ReturnType<typeof createDevApp>, headers: Record<string, string>) =>
      target.request(`${ORIGIN}/__hotsheet/remotes/pair`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', ...headers },
        body: JSON.stringify({ address: 'https://synthetic.example/path', label: 'Synthetic' }),
      });
    const local = await pair(app(grants({ local: true })).app, { cookie, origin: ORIGIN });
    expect(local.status).toBe(400);
    expect(await local.json()).toEqual({
      error: 'Use a protocol and host, with an optional port, and no path or credentials.',
    });
    // Without the local grant (even with admin), without a session, or without a valid one: hidden.
    for (const [reason, device, headers, ok] of [
      ['plain session', {}, { cookie, origin: ORIGIN }, true],
      ['admin only', { admin: true }, { cookie, origin: ORIGIN }, true],
      ['no cookie', { local: true }, { origin: ORIGIN }, true],
      ['rejected session', { local: true }, { cookie, origin: ORIGIN }, false],
    ] as const) {
      const response = await pair(app(grants(device, ok)).app, headers);
      expect(response.status, reason).toBe(404);
    }
    // A local session's change still proves its paired Origin.
    expect((await pair(app(grants({ local: true })).app, { cookie })).status).toBe(403);
    expect((await pair(app(grants({ local: true })).app, { cookie, origin: 'https://foreign.example' })).status).toBe(
      403,
    );
  });

  it('HS2-6GZ1XX forwards each certificate route by its checked name, Download Renewal included', () => {
    for (const path of [
      '/remote-auth/owner/certificates/synthetic-tablet',
      '/remote-auth/owner/certificates/synthetic-tablet/renew',
      '/remote-auth/owner/certificates/synthetic-tablet/export',
      // HS2-KQ8NEP: the same one-time export as a .p12 package.
      '/remote-auth/owner/certificates/synthetic-tablet/export-p12',
      '/remote-auth/owner/host-certificate/renew',
    ])
      expect(forwardsRemoteAuthPath(path), path).toBe(true);
    for (const path of [
      '/remote-auth/owner/certificates/../export',
      '/remote-auth/owner/certificates/.hidden/export',
      '/remote-auth/owner/certificates/synthetic-tablet/export/again',
      '/remote-auth/owner/certificates/synthetic-tablet/export-p12/again',
      '/remote-auth/owner/certificates/synthetic-tablet/export-pem',
      '/remote-auth/owner/host-certificate/export',
    ])
      expect(forwardsRemoteAuthPath(path), path).toBe(false);
    expect(remoteRouteKind('/__hotsheet/remote-auth/owner/certificates/synthetic-tablet/export')).toBe('management');
  });

  it('lets only an admin session reach device management', async () => {
    // An unknown management path passes the grant check and then 404s, without reaching the server.
    const path = `${ORIGIN}/__hotsheet/remote-auth/owner/unknown`;
    const plain = await app(grants({ local: true })).app.request(path, { headers: { cookie } });
    expect(plain.status).toBe(403);
    expect(await plain.json()).toEqual({ error: 'Administrator access required.' });
    expect((await app(grants({}, false)).app.request(path, { headers: { cookie } })).status).toBe(401);
    expect((await app(grants({ admin: true })).app.request(path, { headers: { cookie } })).status).toBe(404);
    const write = await app(grants({ admin: true })).app.request(path, {
      method: 'POST',
      headers: { cookie, origin: 'https://foreign.example' },
    });
    expect(write.status).toBe(403);
  });
});

describe('HS2-4B0KSD session failures reach the page by kind', () => {
  function app(check: (headers: Headers) => Promise<Response>) {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const defaults = Array.from({ length: 10 }, () => undefined) as [
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
    ];
    return createDevApp(true, ...defaults, async () => ({}), check);
  }
  const me = (target: ReturnType<typeof createDevApp>) =>
    target.request('/__hotsheet/checkouts', { headers: { cookie: 'hs2_remote_session=synthetic' } });

  it('keeps the server’s expired and revoked codes and calls anything else invalid', async () => {
    for (const [code, expected] of [
      ['session_expired', 'session_expired'],
      ['session_revoked', 'session_revoked'],
      ['session_invalid', 'session_invalid'],
      [undefined, 'session_invalid'],
    ] as const) {
      const response = await me(app(async () => Response.json({ error: 'no', code }, { status: 401 })));
      expect(response.status).toBe(401);
      expect(await response.json()).toMatchObject({ code: expected });
    }
    expect(remoteSessionFailureCode({ code: 'other' })).toBe('session_invalid');
  });

  it('answers 503 when the host server fails or does not answer, never a lost session', async () => {
    for (const check of [
      async () => Response.json({ error: 'busy' }, { status: 502 }),
      async () => {
        throw new Error('connection refused');
      },
    ]) {
      const response = await me(app(check));
      expect(response.status).toBe(503);
      expect(await response.json()).toMatchObject({ code: 'host_unavailable' });
    }
  });

  it('lets an expired session ask for renewal without a valid session', () => {
    expect(remoteAuthOpenPath('/__hotsheet/remote-auth/renewal')).toBe(true);
    expect(remoteAuthOpenPath('/__hotsheet/remote-auth/pair')).toBe(true);
    expect(remoteAuthOpenPath('/__hotsheet/remote-auth/me')).toBe(false);
    expect(remoteAuthOpenPath('/__hotsheet/remote-auth/owner/devices/D1/renew')).toBe(false);
  });
});

describe('HS2-EVNG66 the launch screen reads the start phase while the host server starts', () => {
  function app(check: (headers: Headers, signal?: AbortSignal) => Promise<Response>, dev: boolean = true) {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const defaults = Array.from({ length: 10 }, () => undefined) as [
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
      undefined,
    ];
    return createDevApp(dev, ...defaults, async () => ({}), check);
  }

  it('answers the start phase without the session check, which waits for that start', async () => {
    // The session check asks the machine server; while a lock holder is slow to bind it never answers.
    const check = vi.fn<(headers: Headers) => Promise<Response>>(() => new Promise<Response>(() => {}));
    const target = app(check);
    for (const headers of [{ cookie: 'hs2_remote_session=synthetic' }, {}] as Record<string, string>[]) {
      const response = await target.request('/__hotsheet/server-start?wait_ms=0', { headers });
      expect(response.status).toBe(200);
      const body = (await response.json()) as Record<string, unknown>;
      // Only the phase and its cursor: nothing about the server, its secret, or any store.
      expect(Object.keys(body).sort()).toEqual(['phase', 'revision']);
      expect(typeof body.revision).toBe('number');
      expect(typeof body.phase).toBe('string');
    }
    expect(check).not.toHaveBeenCalled();
    // Every other gated route still checks the session.
    const gated = vi.fn<(headers: Headers) => Promise<Response>>(async () => Response.json({}, { status: 401 }));
    expect(
      (await app(gated).request('/__hotsheet/checkouts', { headers: { cookie: 'hs2_remote_session=synthetic' } }))
        .status,
    ).toBe(401);
    expect(gated).toHaveBeenCalledTimes(1);
    // A bridge with no local endpoints still has no start route.
    expect((await app(check, false).request('/__hotsheet/server-start?wait_ms=0')).status).toBe(404);
  });

  it('exempts only the start route and the open remote-auth routes', () => {
    expect(remoteSessionExemptPath('/__hotsheet/server-start')).toBe(true);
    expect(remoteSessionExemptPath('/__hotsheet/remote-auth/pair')).toBe(true);
    for (const path of [
      '/__hotsheet/server-start/extra',
      '/__hotsheet/remote-auth/me',
      '/__hotsheet/checkouts',
      '/__hotsheet/folders/choose',
    ])
      expect(remoteSessionExemptPath(path), path).toBe(false);
  });

  it('HS2-286111 cancels the startup credential status session check on browser disconnect', async () => {
    const path = '/__hotsheet/remotes/01ARZ3NDEKTSV4RRFFQ69G5FAV/projects/fixture/credential-access?wait_ms=25000';
    const controller = new AbortController();
    let started: (signal: AbortSignal) => void = () => undefined;
    const observing = new Promise<AbortSignal>((resolve) => (started = resolve));
    const check = vi.fn((_headers: Headers, signal?: AbortSignal) => {
      if (!signal) throw new Error('The session check did not receive cancellation.');
      return new Promise<Response>((resolve) => {
        signal.addEventListener(
          'abort',
          () => {
            resolve(Response.json({}));
          },
          { once: true },
        );
        started(signal);
      });
    });
    const pending = app(check).request(path, {
      headers: { cookie: 'hs2_remote_session=synthetic' },
      signal: controller.signal,
    });
    const signal = await observing;
    expect(signal.aborted).toBe(false);
    controller.abort();
    expect(signal.aborted).toBe(true);
    expect((await pending).status).toBe(503);
    expect(check).toHaveBeenCalledTimes(1);
    expect(remoteSessionExemptPath(path)).toBe(false);
  });
});
