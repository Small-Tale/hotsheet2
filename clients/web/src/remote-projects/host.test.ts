import { resolve } from 'node:path';

import { afterEach, describe, expect, it, vi } from 'vitest';

import { defined } from '../test-defined';
import {
  beginRemotePairing,
  cliBinary,
  discoverRemoteProjects,
  normalizeRemoteAddress,
  privateRemoteConnection,
  remotePeerSession,
  type RemoteRegistryServer,
  removeRemoteServer,
  requestRemoteRenewal,
  useRemoteRegistryServer,
} from './host';
import { remoteRequest } from './transport';

vi.mock('./transport', () => ({ remoteRequest: vi.fn() }));

const SERVER_ID = '01ARZ3NDEKTSV4RRFFQ69G5FAW';

afterEach(() => vi.mocked(remoteRequest).mockReset());

describe('HS2-H4REBS remote server address', () => {
  it('accepts an address without a port and drops a default port from the origin', () => {
    expect(normalizeRemoteAddress('https://peer.example.ts.net')).toBe('https://peer.example.ts.net');
    expect(normalizeRemoteAddress('https://peer.example.ts.net/')).toBe('https://peer.example.ts.net');
    expect(normalizeRemoteAddress('https://peer.example.ts.net:443')).toBe('https://peer.example.ts.net');
    expect(normalizeRemoteAddress('http://peer.example.test')).toBe('http://peer.example.test');
    expect(normalizeRemoteAddress('http://peer.example.test:4174')).toBe('http://peer.example.test:4174');
    expect(normalizeRemoteAddress('https://[::1]:8443')).toBe('https://[::1]:8443');
  });

  it('still refuses paths, credentials, queries, fragments and other schemes', () => {
    for (const value of [
      'https://peer.example.ts.net/path',
      'https://user@peer.example.ts.net',
      'https://user:pass@peer.example.ts.net',
      'https://peer.example.ts.net?query',
      'https://peer.example.ts.net#fragment',
      'ftp://peer.example.test',
    ])
      expect(() => normalizeRemoteAddress(value), value).toThrow(
        'Use a protocol and host, with an optional port, and no path or credentials.',
      );
    for (const value of ['peer.example.ts.net', ' https://peer.example.ts.net', 'https://peer\\example'])
      expect(() => normalizeRemoteAddress(value), value).toThrow('Enter an explicit HTTP or HTTPS server address.');
  });

  it('pairs over publicly trusted HTTPS without a CA file or a pre-session identity read', async () => {
    vi.mocked(remoteRequest).mockResolvedValueOnce(
      Response.json({ id: 'ABCD1234', challenge: 'synthetic-challenge', server_id: SERVER_ID, expires_at: 9e9 }),
    );
    const pairing = await beginRemotePairing('https://peer.example.ts.net', 'Synthetic', 'http://127.0.0.1:4174');
    expect(pairing).toMatchObject({
      approvalId: 'ABCD1234',
      serverId: SERVER_ID,
      origin: 'https://peer.example.ts.net',
    });
    const calls = vi.mocked(remoteRequest).mock.calls;
    // `/remote-identity` is authenticated; the CLI reads it after approval (docs/08 §8.2.1).
    expect(calls.map(([url]) => url.toString())).toEqual(['https://peer.example.ts.net/remote-auth/pair']);
    expect(new Headers(calls[0]?.[1].headers).get('origin')).toBe('http://127.0.0.1:4174');
    // No CA, certificate or key: Node verifies the peer against its public roots.
    expect(calls[0]?.[2]).toEqual({ ca_pem: undefined, client_certificate_pem: undefined, client_key_pem: undefined });
  });

  it('refuses a pairing answer without a valid server id, challenge, or expiry', async () => {
    for (const answer of [
      { id: 'ABCD1234', challenge: 'c', server_id: 'not-a-ulid', expires_at: 9e9 },
      { id: 'ABCD1234', challenge: '', server_id: SERVER_ID, expires_at: 9e9 },
      { id: '', challenge: 'c', server_id: SERVER_ID, expires_at: 9e9 },
      { id: 'ABCD1234', challenge: 'c', server_id: SERVER_ID, expires_at: 'not-a-timestamp' },
      { id: 'ABCD1234', challenge: 'c', server_id: SERVER_ID, expires_at: 0 },
    ]) {
      vi.mocked(remoteRequest).mockResolvedValueOnce(Response.json(answer));
      await expect(
        beginRemotePairing('https://peer.example.ts.net', 'Synthetic', 'http://127.0.0.1:4174'),
      ).rejects.toThrow('This server is not a compatible Hot Sheet 2 peer.');
    }
  });
});

describe('HS2-TY4B90 desktop pairing admission', () => {
  const now = 1_800_000_000_000;
  const address = 'https://peer.example.test';
  const browserOrigin = 'http://127.0.0.1:4174';
  const full = 'Too many pairings are waiting. Try again after one finishes or expires.';
  const answer = (expiresAt: number) =>
    Response.json({
      id: 'synthetic-approval',
      challenge: 'synthetic-challenge',
      server_id: SERVER_ID,
      expires_at: expiresAt,
    });

  const isolatedPairing = async () => {
    vi.resetModules();
    vi.useFakeTimers({ toFake: ['Date'] });
    vi.setSystemTime(now);
    return import('./host');
  };

  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllEnvs();
  });

  it('reserves the in-flight slots, refuses before contacting a peer, and releases a failed start', async () => {
    const { beginRemotePairing } = await isolatedPairing();
    const start = () => beginRemotePairing(address, 'Synthetic', browserOrigin);
    let releasePeerReplies!: () => void;
    const peerRepliesReady = new Promise<void>((resolve) => {
      releasePeerReplies = resolve;
    });
    const request = vi.mocked(remoteRequest);
    request
      .mockImplementationOnce(async () => {
        await peerRepliesReady;
        return new Response(null, { status: 503 });
      })
      .mockImplementation(async () => {
        await peerRepliesReady;
        return answer(now / 1_000 + 900);
      });

    const failed = expect(start()).rejects.toThrow('Remote server returned 503');
    const waiting = Promise.all(Array.from({ length: 63 }, start));
    const overflow = start().then(
      () => undefined,
      (error: unknown) => (error instanceof Error ? error.message : undefined),
    );
    releasePeerReplies();
    await failed;
    await waiting;
    expect(await overflow).toBe(full);
    expect(request).toHaveBeenCalledTimes(64);
    await start();
    expect(request).toHaveBeenCalledTimes(65);
    await expect(start()).rejects.toThrow(full);
    expect(request).toHaveBeenCalledTimes(65);
  });

  it('prunes an expired handle at admission and leaves a live approval retryable', async () => {
    const { beginRemotePairing, finishRemotePairing } = await isolatedPairing();
    const start = () => beginRemotePairing(address, 'Synthetic', browserOrigin);
    const request = vi.mocked(remoteRequest);
    request.mockResolvedValueOnce(answer(now / 1_000 + 1)).mockImplementation(async () => answer(now / 1_000 + 900));

    const expired = await start();
    const [live] = await Promise.all(Array.from({ length: 63 }, start));
    vi.setSystemTime(now + 1_000);
    await start();
    expect(request).toHaveBeenCalledTimes(65);
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'local');
    const { createDevApp } = await import('../dev-server');
    const bridge = createDevApp('local-host');
    const fullResponse = await bridge.request(`${browserOrigin}/__hotsheet/remotes/pair`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ address, label: 'Synthetic' }),
    });
    expect(fullResponse.status).toBe(400);
    expect(await fullResponse.json()).toEqual({ error: full });
    const expiredResponse = await bridge.request(`${browserOrigin}/__hotsheet/remotes/pair/${expired.handle}/redeem`, {
      method: 'POST',
    });
    expect(expiredResponse.status).toBe(409);
    expect(await expiredResponse.json()).toEqual({ error: 'Pairing expired. Start again.' });
    expect(request).toHaveBeenCalledTimes(65);

    request.mockImplementation(async () => new Response(null, { status: 409 }));
    await expect(finishRemotePairing(defined(live).handle)).rejects.toThrow(
      'Approval is pending or expired on the host Mac.',
    );
    await expect(finishRemotePairing(defined(live).handle)).rejects.toThrow(
      'Approval is pending or expired on the host Mac.',
    );
    expect(request).toHaveBeenCalledTimes(67);
    expect(request.mock.calls.slice(-2).map(([url]) => url.toString())).toEqual([
      `${address}/remote-auth/redeem`,
      `${address}/remote-auth/redeem`,
    ]);
  });
});

describe('HS2-GVSJ5Y remote CLI binary', () => {
  it('falls back to the checkout debug CLI for an unset, empty, or whitespace-only override', () => {
    for (const blank of [undefined, '', ' ', '\t\n '])
      expect(cliBinary({ HOTSHEET_CLI_BIN: blank, HOTSHEET_REPO_ROOT: '/work/hotsheet2' })).toBe(
        `${resolve('/work/hotsheet2')}/target/debug/hotsheet-cli`,
      );
  });

  it('uses a relative or absolute override as given', () => {
    expect(cliBinary({ HOTSHEET_CLI_BIN: 'bin/hotsheet-cli' })).toBe('bin/hotsheet-cli');
    expect(cliBinary({ HOTSHEET_CLI_BIN: '/pinned/hotsheet-cli' })).toBe('/pinned/hotsheet-cli');
  });
});

describe('HS2-5NH6E4 credential registry operations through the machine server', () => {
  afterEach(() => {
    useRemoteRegistryServer(undefined);
  });

  it('HS2-XYNRBG shares five concurrent discoveries and reads again after settlement', async () => {
    const finishes: Array<(response: Response) => void> = [];
    const server = vi.fn<RemoteRegistryServer>(
      () =>
        new Promise((resolve) => {
          finishes.push(resolve);
        }),
    );
    useRemoteRegistryServer(server);
    const pending = Array.from({ length: 5 }, () => discoverRemoteProjects('same-binding'));
    const calls = server.mock.calls.length;
    for (const finish of finishes.splice(0)) finish(Response.json({ checkouts: [] }));
    // Resolve all calls on the old implementation so a failing assertion leaves no pending work.
    expect(calls).toBe(1);
    await expect(Promise.all(pending)).resolves.toEqual(Array(5).fill({ checkouts: [] }));
    const retry = discoverRemoteProjects('same-binding');
    expect(server).toHaveBeenCalledTimes(2);
    defined(finishes[0])(Response.json({ checkouts: [{ id: 'fresh' }] }));
    await expect(retry).resolves.toEqual({ checkouts: [{ id: 'fresh' }] });
  });

  it('HS2-XYNRBG releases failed discoveries for retry and keeps bindings independent', async () => {
    const finishes: Array<(response: Response) => void> = [];
    const server = vi.fn<RemoteRegistryServer>(
      () =>
        new Promise((resolve) => {
          finishes.push(resolve);
        }),
    );
    useRemoteRegistryServer(server);
    const left = discoverRemoteProjects('left');
    const same = discoverRemoteProjects('left');
    const right = discoverRemoteProjects('right');
    const results = Promise.allSettled([left, same, right]);
    expect(server).toHaveBeenCalledTimes(2);
    defined(finishes[0])(Response.json({ error: 'private details' }, { status: 409 }));
    defined(finishes[1])(Response.json({ checkouts: [] }));
    expect(await results).toEqual([
      {
        status: 'rejected',
        reason: new Error('Remote registry request failed. Check the server identity and pairing.'),
      },
      {
        status: 'rejected',
        reason: new Error('Remote registry request failed. Check the server identity and pairing.'),
      },
      { status: 'fulfilled', value: { checkouts: [] } },
    ]);
    const retry = discoverRemoteProjects('left');
    expect(server).toHaveBeenCalledTimes(3);
    defined(finishes[2])(Response.json({ checkouts: [] }));
    await expect(retry).resolves.toEqual({ checkouts: [] });
  });

  it('HS2-XYNRBG isolates a replacement host from old pending completions', async () => {
    let finishOld!: (response: Response) => void;
    let finishNew!: (response: Response) => void;
    const oldServer = vi.fn<RemoteRegistryServer>(
      () =>
        new Promise((resolve) => {
          finishOld = resolve;
        }),
    );
    const newServer = vi.fn<RemoteRegistryServer>(
      () =>
        new Promise((resolve) => {
          finishNew = resolve;
        }),
    );
    useRemoteRegistryServer(oldServer);
    const old = discoverRemoteProjects('same-binding');
    useRemoteRegistryServer(newServer);
    const replacement = discoverRemoteProjects('same-binding');
    finishOld(Response.json({ host_name: 'old' }));
    await old;
    useRemoteRegistryServer(newServer);
    const joined = discoverRemoteProjects('same-binding');
    expect(oldServer).toHaveBeenCalledTimes(1);
    expect(newServer).toHaveBeenCalledTimes(1);
    finishNew(Response.json({ host_name: 'new' }));
    await expect(Promise.all([replacement, joined])).resolves.toEqual([{ host_name: 'new' }, { host_name: 'new' }]);
  });

  it('sends every credential-reading operation to the server, with the bridge header only on the connection', async () => {
    const calls: Array<[string, string, { headers?: Record<string, string>; body?: string } | undefined]> = [];
    const server: RemoteRegistryServer = (method, path, init) => {
      calls.push([method, path, init]);
      return Promise.resolve(Response.json({ path }));
    };
    useRemoteRegistryServer(server);
    const id = 'binding/1';
    await expect(discoverRemoteProjects(id)).resolves.toEqual({ path: '/remotes/binding%2F1/checkouts' });
    await privateRemoteConnection(id);
    await remotePeerSession(id);
    await requestRemoteRenewal(id);
    await removeRemoteServer(id, 7);
    expect(calls.map(([method, path]) => `${method} ${path}`)).toEqual([
      'GET /remotes/binding%2F1/checkouts',
      'GET /remotes/binding%2F1/bridge-connection',
      'GET /remotes/binding%2F1/session',
      'POST /remotes/binding%2F1/renew',
      'DELETE /remotes/binding%2F1',
    ]);
    expect(defined(calls[1])[2]?.headers).toEqual({ 'x-hotsheet-bridge-credential': '1' });
    for (const index of [0, 2, 3])
      expect(defined(calls[index])[2]?.headers?.['x-hotsheet-bridge-credential']).toBeUndefined();
    expect(JSON.parse(defined(calls[4])[2]?.body ?? '')).toEqual({ expected_revision: 7 });
  });

  it('keeps refusals, unreachable servers and malformed replies generic', async () => {
    useRemoteRegistryServer(() =>
      Promise.resolve(Response.json({ error: 'peer 10.0.0.9 refused synthetic-secret' }, { status: 502 })),
    );
    const refused = await privateRemoteConnection('a').catch((error: unknown) => error);
    expect(refused).toEqual(new Error('Remote registry request failed. Check the server identity and pairing.'));
    useRemoteRegistryServer(() => Promise.reject(new Error('connect ECONNREFUSED 127.0.0.1:4100')));
    await expect(remotePeerSession('a')).rejects.toThrow('Remote registry server is unavailable.');
    useRemoteRegistryServer(() => Promise.resolve(new Response('not json')));
    await expect(discoverRemoteProjects('a')).rejects.toThrow('Remote registry returned an invalid response.');
  });
});
