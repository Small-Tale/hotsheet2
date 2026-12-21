import { once } from 'node:events';
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import type { Duplex } from 'node:stream';

import { Hono } from 'hono';
import { afterAll, afterEach, describe, expect, it, vi } from 'vitest';
import { WebSocket, WebSocketServer } from 'ws';

import { createLocalHostApp } from './local-host';
import {
  installPeerWebSocketGateway,
  isPeerGatewayPath,
  PEER_GATEWAY_PREFIXES,
  peerGateway,
  peerGatewayUrl,
} from './peer-gateway';

const SERVER = 'http://127.0.0.1:9';
const SERVER_SOURCE = resolve(__dirname, '../../../crates/hotsheet-server/src');
// Routes that only exist inside `#[cfg(test)]` modules of non-test source files.
const TEST_FIXTURE_ROUTES = new Set(['api', 'busy', 'fast', 'ok', 'panics']);

afterEach(() => vi.unstubAllEnvs());

function rustSources(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return rustSources(path);
    return entry.name.endsWith('.rs') && !/test/.test(entry.name) ? [path] : [];
  });
}

// A synthetic client build, so a path the gateway leaves alone reaches the host's own static routes
// (a missing build would answer 503 instead, HS2-CDSDSR).
const DIST = mkdtempSync(join(tmpdir(), 'hs-peer-gateway-dist-'));
writeFileSync(join(DIST, 'index.html'), '<title>synthetic client</title>');
afterAll(() => {
  rmSync(DIST, { recursive: true, force: true });
});

function host(forward: typeof fetch, resolveServer = async () => SERVER) {
  return createLocalHostApp(DIST, new Hono(), undefined, peerGateway(resolveServer, forward));
}

function listen(server: Server): Promise<number> {
  return new Promise((done) => {
    server.listen(0, '127.0.0.1', () => {
      done((server.address() as AddressInfo).port);
    });
  });
}

describe('HS2-H4REBS peer gateway', () => {
  it('covers exactly the machine server router', () => {
    const routes = new Set<string>();
    for (const file of rustSources(SERVER_SOURCE)) {
      for (const match of readFileSync(file, 'utf8').matchAll(/\.route\(\s*"\/([^"/]*)/g)) {
        if (!match[1] || TEST_FIXTURE_ROUTES.has(match[1])) continue;
        // HS2-KQ8NEP: this exact route belongs to the separate, short-lived HTTPS listener.
        if (file === join(SERVER_SOURCE, 'enrollment.rs') && match[1] === 'enroll') continue;
        routes.add(match[1]);
      }
    }
    expect([...PEER_GATEWAY_PREFIXES].sort()).toEqual([...routes].sort());
  });

  it('recognizes only machine routes, never the application or the bridge', () => {
    for (const path of [
      '/remote-identity',
      '/remote-identity/credential-access',
      '/remote-auth/pair',
      '/remote-change/health',
      '/checkouts/a/tickets',
      '/rt/tickets/ws',
      '/tickets',
      // HS2-9A60CG: forwarded like every machine route; the server checks the paired session.
      '/ai-hooks/subagent-progress',
      '/announcer/settings',
    ])
      expect(isPeerGatewayPath(path), path).toBe(true);
    // HS2-WFNQKA: the server no longer has the legacy `/ws/` change routes.
    for (const path of [
      '/',
      '/index.html',
      '/assets/app.js',
      '/__hotsheet/remotes',
      '/ux-demo',
      '/remote-identityx',
      '/enroll/synthetic-token', // HS2-KQ8NEP: never forward enrollment capabilities.
      '/ws/sync',
    ])
      expect(isPeerGatewayPath(path), path).toBe(false);
    expect(peerGatewayUrl(SERVER, '/rt/tickets/ws?secret=s&checkout=a&secret=t').toString()).toBe(
      `${SERVER}/rt/tickets/ws?checkout=a`,
    );
  });

  it('forwards a peer request on a remote-mode host without any machine secret', async () => {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const forward = vi.fn<typeof fetch>(
      async () =>
        new Response('{"server_id":"synthetic"}', {
          status: 201,
          headers: { 'content-type': 'application/json', 'set-cookie': 'hs2_remote_session=issued; HttpOnly' },
        }),
    );
    const response = await host(forward).request('https://peer.example.ts.net/remote-auth/redeem?secret=s&x=1', {
      method: 'POST',
      headers: {
        cookie: 'hs2_remote_session=synthetic',
        origin: 'http://127.0.0.1:4174',
        'x-hotsheet-csrf': 'synthetic-csrf',
        'x-hotsheet-secret': 'smuggled',
        authorization: 'Bearer smuggled',
        'content-type': 'application/json',
      },
      body: '{"id":"ABCD"}',
    });
    expect(response.status).toBe(201);
    expect(response.headers.get('set-cookie')).toBe('hs2_remote_session=issued; HttpOnly');
    expect(await response.json()).toEqual({ server_id: 'synthetic' });
    const [url, init] = forward.mock.calls[0] ?? [];
    expect(url instanceof URL ? url.href : url).toBe(`${SERVER}/remote-auth/redeem?x=1`);
    const headers = new Headers(init?.headers);
    expect(headers.get('x-hotsheet-secret')).toBeNull();
    expect(headers.get('authorization')).toBeNull();
    expect(headers.get('cookie')).toBe('hs2_remote_session=synthetic');
    expect(headers.get('origin')).toBe('http://127.0.0.1:4174');
    expect(headers.get('x-hotsheet-csrf')).toBe('synthetic-csrf');
    expect(new TextDecoder().decode(init?.body as ArrayBuffer)).toBe('{"id":"ABCD"}');
  });

  it('stays out of the way on a local-mode host and for application paths', async () => {
    const forward = vi.fn<typeof fetch>();
    // Unforwarded paths get the host's own answers: the client document for an application route,
    // and 404 for a missing hashed asset.
    const page = async (path: string) => (await host(forward).request(path)).text();
    expect(await page('/remote-identity')).toContain('synthetic client');
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    for (const path of ['/', '/__hotsheet/remotes']) expect(await page(path), path).toContain('synthetic client');
    expect((await host(forward).request('/assets/missing.js')).status).toBe(404);
    expect(forward).not.toHaveBeenCalled();
  });

  it('HS2-286111 relays the paired credential status cursor with the peer session', async () => {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const forward = vi.fn<typeof fetch>(async () => Response.json({ revision: 3, phase: 'waiting' }));
    const path = '/remote-identity/credential-access?after=2&wait_ms=25000';
    const response = await host(forward).request(`https://peer.example.ts.net${path}`, {
      headers: { cookie: 'hs2_remote_session=synthetic', 'x-hotsheet-secret': 'smuggled' },
    });
    expect(await response.json()).toEqual({ revision: 3, phase: 'waiting' });
    const [url, forwarded] = forward.mock.calls[0] ?? [];
    expect(url instanceof URL && url.href).toBe(`${SERVER}${path}`);
    const headers = new Headers(forwarded?.headers);
    expect(headers.get('cookie')).toBe('hs2_remote_session=synthetic');
    expect(headers.get('x-hotsheet-secret')).toBeNull();
  });

  it('answers 503 when this host cannot reach its own machine server', async () => {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const unreachable = host(vi.fn<typeof fetch>(async () => Promise.reject(new Error('down'))));
    expect((await unreachable.request('/remote-identity')).status).toBe(503);
    const unresolved = host(vi.fn<typeof fetch>(), async () => Promise.reject(new Error('no server')));
    expect((await unresolved.request('/remote-identity')).status).toBe(503);
  });

  it.each([
    ['/rt/tickets/ws', 'hello', 'echo:hello'],
    ['/rt/host/ws', '{"type":"hello","protocol":1}', '{"type":"incompatible","protocol":2}'],
  ])('relays %s with its own session and preserves the upstream reply', async (path, requestText, replyText) => {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const machine = createServer();
    const upstream = new WebSocketServer({ server: machine });
    const seen = new Promise<{ url: string; cookie?: string; secret?: string }>((done) =>
      upstream.on('connection', (socket, request) => {
        socket.on('message', (data) => {
          const received = (data as Buffer).toString();
          socket.send(received === requestText ? replyText : `unexpected:${received}`);
        });
        done({
          url: request.url ?? '',
          cookie: request.headers.cookie,
          secret: request.headers['x-hotsheet-secret'] as string | undefined,
        });
      }),
    );
    const machinePort = await listen(machine);
    const gatewayServer = createServer();
    installPeerWebSocketGateway(gatewayServer, async () => `http://127.0.0.1:${machinePort}`);
    const gatewayPort = await listen(gatewayServer);
    try {
      const caller = new WebSocket(`ws://127.0.0.1:${gatewayPort}${path}?checkout=a&secret=smuggled`, {
        headers: { cookie: 'hs2_remote_session=synthetic', 'x-hotsheet-secret': 'smuggled' },
      });
      const reply = new Promise<string>((done) => {
        caller.on('message', (data) => {
          done((data as Buffer).toString());
        });
      });
      await new Promise((done) => caller.on('open', done));
      caller.send(requestText);
      expect(await reply).toBe(replyText);
      expect(await seen).toEqual({
        url: `${path}?checkout=a`,
        cookie: 'hs2_remote_session=synthetic',
        secret: undefined,
      });
      caller.close();
    } finally {
      upstream.close();
      await new Promise((done) => gatewayServer.close(done));
      await new Promise((done) => machine.close(done));
    }
  });

  it('cancels a held peer upgrade after disconnect and opens a fresh stream (HS2-PGFE7R)', async () => {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const machine = createServer(),
      upstream = new WebSocketServer({ noServer: true }),
      gateway = createServer();
    const callers: WebSocket[] = [],
      machineSockets = new Set<Duplex>(),
      received: string[] = [];
    machine.on('upgrade', (_request, socket) => {
      machineSockets.add(socket);
      socket.on('error', () => undefined);
      socket.once('close', () => machineSockets.delete(socket));
    });
    try {
      const machinePort = await listen(machine);
      installPeerWebSocketGateway(gateway, async () => `http://127.0.0.1:${machinePort}`);
      const gatewayPort = await listen(gateway),
        route = '/rt/tickets/ws?checkout=peer-test',
        signal = AbortSignal.timeout(10_000);
      const connect = () => {
        const caller = new WebSocket(`ws://127.0.0.1:${gatewayPort}${route}`, {
          headers: { cookie: 'hs2_remote_session=synthetic' },
        });
        caller.on('error', () => undefined);
        callers.push(caller);
        return caller;
      };
      const requested = once(machine, 'upgrade', { signal }),
        first = connect();
      const [, [request, socket]] = (await Promise.all([once(first, 'open', { signal }), requested])) as [
        unknown,
        [IncomingMessage, Duplex, Buffer],
      ];
      expect(request.url).toBe(route);
      expect(machineSockets.has(socket)).toBe(true);
      // The raw HTTP upgrade can stay half-open. End our side only after the peer sends EOF.
      let upstreamSentEof = false;
      socket.once('end', () => {
        upstreamSentEof = true;
        socket.end();
      });
      socket.resume();
      const barrier = Buffer.from('caller frame queued'),
        pong = once(first, 'pong', { signal });
      first.send('queued for closed caller');
      first.ping(barrier);
      await expect(pong).resolves.toEqual([barrier]);
      expect(socket.destroyed).toBe(false);
      expect(upstream.clients.size).toBe(0);

      const callerClosed = once(first, 'close', { signal });
      const heldClosed = new Promise<void>((done) => socket.once('close', done));
      const deadline = once(signal, 'abort').then(() => {
        throw new Error('The disconnected caller left its held upstream handshake open');
      });
      first.close();
      await Promise.all([callerClosed, Promise.race([heldClosed, deadline])]);
      expect(upstreamSentEof).toBe(true);
      expect(machineSockets.has(socket)).toBe(false);
      expect(upstream.clients.size).toBe(0);

      machine.once('upgrade', (nextRequest, nextSocket, head) => {
        upstream.handleUpgrade(nextRequest, nextSocket, head, (peer) => {
          peer.on('message', (data, binary) => {
            received.push((data as Buffer).toString());
            peer.send(data, { binary });
          });
        });
      });
      const second = connect();
      await once(second, 'open', { signal });
      const echo = once(second, 'message', { signal });
      second.send('fresh frame');
      await expect(echo).resolves.toEqual([Buffer.from('fresh frame'), false]);
      expect(received).toEqual(['fresh frame']);
    } finally {
      for (const caller of callers) caller.terminate();
      for (const socket of machineSockets) socket.destroy();
      await Promise.all(
        [upstream, gateway, machine].map(
          (server) =>
            new Promise<void>((done) => {
              server.close(() => {
                done();
              });
            }),
        ),
      );
    }
  });

  it('preserves a peer protocol mismatch in the HTTP fallback (HS2-WY8QZX)', async () => {
    vi.stubEnv('HOTSHEET_BROWSER_AUTH_MODE', 'remote');
    const mismatch = { code: 'realtime_protocol_mismatch', protocol: 2, error: 'Another realtime protocol' };
    const response = await host(vi.fn<typeof fetch>(async () => Response.json(mismatch, { status: 409 }))).request(
      'https://peer.example.ts.net/rt/host/poll?protocol=1',
      { headers: { cookie: 'hs2_remote_session=synthetic' } },
    );
    expect(response.status).toBe(409);
    expect(await response.json()).toEqual(mismatch);
  });
});
