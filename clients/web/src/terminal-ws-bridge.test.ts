import { EventEmitter, on, once } from 'node:events';
import { createServer, type IncomingMessage } from 'node:http';
import { type Duplex, PassThrough } from 'node:stream';

import { afterEach, describe, expect, it, vi } from 'vitest';
import WebSocket, { WebSocketServer } from 'ws';

import { CHANGE_WS_MUX_PATH, type ChangeWsMessage } from './change-ws-mux';
import {
  browserProjectWebSocketTarget,
  browserTerminalAttachTarget,
  installProjectWebSocketBridge,
  installTerminalWebSocketBridge,
  isProjectWebSocketPath,
  webSocketRawText,
  withRealtimeClientBuild,
  withTerminalReplayParams,
} from './terminal-ws-bridge';
import { defined } from './test-defined';

const servers: Array<{ close(callback: () => void): void }> = [];
afterEach(async () => {
  // ws waits for every connected client before its close callback runs. A bridge may still
  // have an upstream socket after the browser side closes, so end fixture clients first.
  for (const server of servers) {
    if (server instanceof WebSocketServer) {
      for (const client of server.clients) client.terminate();
    }
  }
  await Promise.all(
    servers.splice(0).map(
      (server) =>
        new Promise<void>((resolve) => {
          server.close(() => {
            resolve();
          });
        }),
    ),
  );
});
const listen = async (server: ReturnType<typeof createServer>) => {
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const address = server.address();
  if (!address || typeof address === 'string') throw new Error('missing test address');
  return address.port;
};

describe('terminal WebSocket bridge', () => {
  it('closes a still-connected upstream socket during fixture teardown (HS2-70EEEY)', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp });
    servers.push(upstream, upstreamHttp);
    const port = await listen(upstreamHttp),
      client = new WebSocket(`ws://127.0.0.1:${port}`);
    client.on('error', () => undefined);
    await once(client, 'open');
    expect(upstream.clients.size).toBe(1);
  });

  it('parses only credential-free project terminal attach paths', async () => {
    const resolve = (project: string, terminal: string) => `${project}:${terminal}`;
    await expect(
      browserTerminalAttachTarget('/__hotsheet/project-api/project%20one/terminals/codex%2Fmain/attach', resolve),
    ).resolves.toBe('project one:codex/main');
    await expect(
      browserTerminalAttachTarget('/__hotsheet/project-api/project/terminals', resolve),
    ).resolves.toBeUndefined();
  });

  it('forwards only the replay negotiation parameters to the authenticated upstream (HS2-K93QHA)', async () => {
    const resolve = (project: string, terminal: string) =>
      `ws://127.0.0.1:9/terminals/${terminal}/attach?secret=s&project=${project}`;
    const target = await browserTerminalAttachTarget(
      '/__hotsheet/project-api/p/terminals/main/attach?replay_protocol=2&replay_max_bytes=4096&replay_encoding=deflate-raw&resume_from=77&replay_tail_bytes=32768&secret=forged&other=1',
      resolve,
    );
    const url = new URL(target ?? '');
    expect(url.searchParams.get('secret')).toBe('s');
    expect(url.searchParams.get('project')).toBe('p');
    expect(url.searchParams.get('replay_protocol')).toBe('2');
    expect(url.searchParams.get('replay_max_bytes')).toBe('4096');
    expect(url.searchParams.get('replay_encoding')).toBe('deflate-raw');
    expect(url.searchParams.get('resume_from')).toBe('77');
    expect(url.searchParams.get('replay_tail_bytes')).toBe('32768');
    expect(url.searchParams.has('other')).toBe(false);
    expect(withTerminalReplayParams('not a url', new URLSearchParams('other=1'))).toBe('not a url');
  });

  it('awaits asynchronous supervision before resolving a reconnect target', async () => {
    const resolve = async (project: string, terminal: string) => {
      await Promise.resolve();
      return `${project}:${terminal}`;
    };
    await expect(
      browserTerminalAttachTarget('/__hotsheet/project-api/project/terminals/main/attach', resolve),
    ).resolves.toBe('project:main');
  });

  it('routes the credential-free project sync path separately from terminal attaches', async () => {
    const terminal = vi.fn(async (project: string, id: string) => `terminal:${project}:${id}`),
      sync = vi.fn(async (project: string) => `sync:${project}`);
    await expect(
      browserProjectWebSocketTarget('/__hotsheet/project-api/project%20one/ws/sync', terminal, sync),
    ).resolves.toBe('sync:project one');
    await expect(
      browserProjectWebSocketTarget('/__hotsheet/project-api/project%20one/terminals/main/attach', terminal, sync),
    ).resolves.toBe('terminal:project one:main');
    expect(sync).toHaveBeenCalledOnce();
    // The browser tab's client id passes through so the server can track which projects are open.
    await expect(
      browserProjectWebSocketTarget('/__hotsheet/project-api/project%20one/ws/sync?client=tab-1', terminal, sync),
    ).resolves.toBe('sync:project one');
    expect(sync).toHaveBeenLastCalledWith('project one', 'tab-1');
  });

  it('forwards text and binary frames across an actual WebSocket upgrade', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp });
    servers.push(upstream, upstreamHttp);
    upstream.on('connection', (socket) => {
      socket.on('message', (data, binary) => {
        socket.send(data, { binary });
      });
    });
    const upstreamPort = await listen(upstreamHttp),
      bridgeHttp = createServer();
    servers.push(bridgeHttp);
    installTerminalWebSocketBridge(
      { httpServer: bridgeHttp },
      () => `ws://127.0.0.1:${upstreamPort}/terminals/test/attach?secret=server-only`,
    );
    const bridgePort = await listen(bridgeHttp);
    const client = new WebSocket(`ws://127.0.0.1:${bridgePort}/__hotsheet/project-api/project/terminals/test/attach`);
    await once(client, 'open');
    client.send('hello');
    const [text] = await once(client, 'message');
    expect(text.toString()).toBe('hello');
    client.send(Uint8Array.from([1, 2, 3]));
    const [binary] = await once(client, 'message');
    expect([...(binary as Buffer)]).toEqual([1, 2, 3]);
    client.close();
    await once(client, 'close');
  });

  it('flushes terminal frames queued before the upstream opens in order (HS2-XWCKNP)', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ noServer: true }),
      bridgeHttp = createServer();
    servers.push(upstream, upstreamHttp, bridgeHttp);
    const upstreamPort = await listen(upstreamHttp);
    installTerminalWebSocketBridge(
      { httpServer: bridgeHttp },
      () => `ws://127.0.0.1:${upstreamPort}/terminals/test/attach`,
    );
    const bridgePort = await listen(bridgeHttp),
      signal = AbortSignal.timeout(10_000);
    let heldSocket: Duplex | undefined;
    const requested = once(upstreamHttp, 'upgrade', { signal }).then((args) => {
      const [request, socket, head] = args as [IncomingMessage, Duplex, Buffer];
      heldSocket = socket;
      return { request, socket, head };
    });
    const browser = new WebSocket(`ws://127.0.0.1:${bridgePort}/__hotsheet/project-api/project/terminals/test/attach`);
    // Terminating a connecting client during failed fixture setup can emit an error.
    browser.on('error', () => undefined);
    const echoes = on(browser, 'message', { signal });
    const queuedText = 'queued text',
      queuedBinary = Buffer.from([0, 5, 255]),
      liveText = 'live text',
      barrier = Buffer.from('queued frames received');
    const upstreamFrames: Array<[WebSocket.RawData, boolean]> = [];
    try {
      const [, { request, socket, head }] = await Promise.all([once(browser, 'open', { signal }), requested]);
      const pong = once(browser, 'pong', { signal });
      browser.send(queuedText);
      browser.send(queuedBinary);
      // The pinned ws receiver handles earlier message frames before responding to this ping.
      browser.ping(barrier);
      await expect(pong).resolves.toEqual([barrier]);
      expect(upstream.clients.size).toBe(0);

      upstream.handleUpgrade(request, socket, head, (peer) => {
        peer.on('message', (data, binary) => {
          upstreamFrames.push([data, binary]);
          peer.send(data, { binary });
        });
      });
      const firstEcho = await echoes.next(),
        secondEcho = await echoes.next();
      expect(firstEcho.value).toEqual([Buffer.from(queuedText), false]);
      expect(secondEcho.value).toEqual([queuedBinary, true]);

      browser.send(liveText);
      const liveEcho = await echoes.next();
      expect(liveEcho.value).toEqual([Buffer.from(liveText), false]);
      expect(upstreamFrames).toEqual([
        [Buffer.from(queuedText), false],
        [queuedBinary, true],
        [Buffer.from(liveText), false],
      ]);
    } finally {
      browser.terminate();
      heldSocket?.destroy();
      await echoes.return?.();
    }
  });

  it('bridges a real-time channel socket to its project server with the server-only secret (HS2-5K3XFW)', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp }),
      requested: string[] = [];
    servers.push(upstream, upstreamHttp);
    upstream.on('connection', (socket, request) => {
      requested.push(request.url ?? '');
      socket.on('message', (data, binary) => {
        socket.send(data, { binary });
      });
    });
    const upstreamPort = await listen(upstreamHttp),
      bridgeHttp = createServer(),
      sync = vi.fn(() => `ws://127.0.0.1:${upstreamPort}/ws/sync?secret=server-only&checkout=p&client=tab`);
    servers.push(bridgeHttp);
    installProjectWebSocketBridge({ httpServer: bridgeHttp }, () => undefined, sync);
    const bridgePort = await listen(bridgeHttp);
    // The browser's own query never reaches the server: the bridge supplies the credential.
    const client = new WebSocket(
      `ws://127.0.0.1:${bridgePort}/__hotsheet/project-api/p/rt/host/ws?secret=browser&checkout=other`,
    );
    await once(client, 'open');
    client.send('{"type":"hello"}');
    const [echo] = await once(client, 'message');
    expect(echo.toString()).toBe('{"type":"hello"}');
    expect(requested).toEqual(['/rt/host/ws?secret=server-only&checkout=p']);
    expect(sync).toHaveBeenCalledWith('p');
    client.close();
    await once(client, 'close');
    for (const path of ['tickets', 'host', 'terminal'])
      expect(isProjectWebSocketPath(`/__hotsheet/project-api/p/rt/${path}/ws`), path).toBe(true);
    expect(isProjectWebSocketPath('/__hotsheet/project-api/p/rt/other/ws')).toBe(false);
    await expect(
      browserProjectWebSocketTarget(
        '/__hotsheet/project-api/p/rt/tickets/ws',
        () => undefined,
        () => undefined,
      ),
    ).resolves.toBeUndefined();
    // HS2-PYP3P1, HS2-MA5VQA: the tickets channel keeps the session's own checkout for its target lines and
    // orchestration timeline; the terminal has none.
    const session = () => 'ws://127.0.0.1:1/ws/sync?secret=server-only&checkout=p&client=tab';
    await expect(
      browserProjectWebSocketTarget('/__hotsheet/project-api/p/rt/tickets/ws?checkout=other', () => undefined, session),
    ).resolves.toBe('ws://127.0.0.1:1/rt/tickets/ws?secret=server-only&checkout=p');
    await expect(
      browserProjectWebSocketTarget('/__hotsheet/project-api/p/rt/terminal/ws', () => undefined, session),
    ).resolves.toBe('ws://127.0.0.1:1/rt/terminal/ws?secret=server-only');
    // HS2-44YMZ1: a named tab binds its tickets channel to the session's checkout scope; the terminal
    // and host channels, a repeated or malformed tab id, and a session without a checkout never do.
    await expect(
      browserProjectWebSocketTarget(
        '/__hotsheet/project-api/p/rt/tickets/ws?client=tab-1&checkout=other&scope=other',
        () => undefined,
        session,
      ),
    ).resolves.toBe('ws://127.0.0.1:1/rt/tickets/ws?secret=server-only&checkout=p&scope=checkout&client=tab-1');
    for (const query of ['client=a&client=b', 'client=tab%2F1', 'client='])
      await expect(
        browserProjectWebSocketTarget(`/__hotsheet/project-api/p/rt/tickets/ws?${query}`, () => undefined, session),
        query,
      ).resolves.toBe('ws://127.0.0.1:1/rt/tickets/ws?secret=server-only&checkout=p');
    await expect(
      browserProjectWebSocketTarget('/__hotsheet/project-api/p/rt/host/ws?client=tab-1', () => undefined, session),
    ).resolves.toBe('ws://127.0.0.1:1/rt/host/ws?secret=server-only&checkout=p');
    await expect(
      browserProjectWebSocketTarget(
        '/__hotsheet/project-api/p/rt/tickets/ws?client=tab-1',
        () => undefined,
        () => 'ws://127.0.0.1:1/ws/sync?secret=server-only',
      ),
    ).resolves.toBe('ws://127.0.0.1:1/rt/tickets/ws?secret=server-only');
  });

  it('passes a terminal-ended close code to the browser, and a plain close stays plain (HS2-QWT94V)', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp });
    servers.push(upstream, upstreamHttp);
    upstream.on('connection', (socket) => {
      socket.on('message', (data) => {
        if (webSocketRawText(data) === 'end') socket.close(4000, 'terminal ended');
        else socket.terminate();
      });
    });
    const upstreamPort = await listen(upstreamHttp),
      bridgeHttp = createServer();
    servers.push(bridgeHttp);
    installTerminalWebSocketBridge(
      { httpServer: bridgeHttp },
      () => `ws://127.0.0.1:${upstreamPort}/terminals/test/attach?secret=server-only`,
    );
    const bridgePort = await listen(bridgeHttp);
    const closeAfter = async (message: string) => {
      const client = new WebSocket(`ws://127.0.0.1:${bridgePort}/__hotsheet/project-api/project/terminals/test/attach`);
      await once(client, 'open');
      client.send(message);
      const [code, reason] = (await once(client, 'close')) as [number, Buffer];
      return { code, reason: reason.toString() };
    };
    expect(await closeAfter('end')).toEqual({ code: 4000, reason: 'terminal ended' });
    // A dropped upstream (no close frame) reaches the browser as a plain close it reconnects after.
    expect((await closeAfter('drop')).code).toBe(1005);
  });

  it('refuses an unresolvable project socket at once and leaves other upgrade paths alone (HS2-CNWHW3)', async () => {
    const bridgeHttp = createServer();
    servers.push(bridgeHttp);
    installProjectWebSocketBridge(
      { httpServer: bridgeHttp },
      () => undefined,
      () => undefined,
    );
    const port = await listen(bridgeHttp);
    for (const path of [
      '/__hotsheet/project-api/closed/ws/sync',
      '/__hotsheet/project-api/closed/terminals/t1/attach',
    ]) {
      const started = Date.now(),
        client = new WebSocket(`ws://127.0.0.1:${port}${path}`);
      client.on('error', () => undefined);
      const [, response] = (await once(client, 'unexpected-response')) as [unknown, { statusCode?: number }];
      expect(response.statusCode).toBe(404);
      // Well inside the browser transport's 2 s handshake timeout.
      expect(Date.now() - started).toBeLessThan(2_000);
      client.terminate();
    }
    // A path the bridge does not own is left to its own handler (Vite HMR), untouched.
    const foreign: Array<{ destroyed: boolean; destroy(): void }> = [];
    bridgeHttp.on('upgrade', (request: { url?: string }, socket: { destroyed: boolean; destroy(): void }) => {
      if (request.url === '/vite-hmr') foreign.push(socket);
    });
    let settled = false;
    const other = new WebSocket(`ws://127.0.0.1:${port}/vite-hmr`);
    other.on('unexpected-response', () => (settled = true));
    other.on('error', () => (settled = true));
    await vi.waitFor(() => {
      expect(foreign).toHaveLength(1);
    });
    await new Promise((resolve) => setTimeout(resolve, 150));
    expect(settled).toBe(false);
    expect(foreign[0]?.destroyed).toBe(false);
    defined(foreign[0]).destroy();
    other.terminate();
    expect(isProjectWebSocketPath('/__hotsheet/project-api/p/ws/sync?client=c')).toBe(true);
    expect(isProjectWebSocketPath('/vite-hmr')).toBe(false);
    expect(isProjectWebSocketPath(undefined)).toBe(false);
  });

  it('survives a browser resetting a project socket mid-resolve and leaves foreign sockets alone (HS2-D95TXJ)', async () => {
    const httpServer = new EventEmitter();
    let finishResolve: (target: string | undefined) => void = () => undefined;
    installProjectWebSocketBridge(
      { httpServer },
      () => undefined,
      () =>
        new Promise<string | undefined>((resolve) => {
          finishResolve = resolve;
        }),
    );
    const projectSocket = new PassThrough(),
      foreignSocket = new PassThrough();
    httpServer.emit('upgrade', { url: '/__hotsheet/project-api/p/ws/sync' }, projectSocket, Buffer.alloc(0));
    httpServer.emit('upgrade', { url: '/vite-hmr' }, foreignSocket, Buffer.alloc(0));
    // Node's HTTP server leaves upgraded sockets without an error listener; a reset while the target
    // is still resolving used to throw out of the dev server's event loop.
    expect(() =>
      projectSocket.emit('error', Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' })),
    ).not.toThrow();
    expect(projectSocket.destroyed).toBe(true);
    // A resolve that settles after the reset neither writes to nor upgrades the dead socket.
    finishResolve('ws://127.0.0.1:1/ws/sync');
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(foreignSocket.listenerCount('error')).toBe(0);
    foreignSocket.destroy();
  });

  it('forwards live project change frames without exposing the upstream secret', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp });
    servers.push(upstream, upstreamHttp);
    let upstreamUrl = '';
    upstream.on('connection', (socket, request) => {
      upstreamUrl = request.url ?? '';
      socket.send(JSON.stringify({ cursor: 1, store: 'local', kind: 'created', id: '01', slug: 'HS2-ONE' }));
      socket.send('overflow');
      socket.close();
    });
    const upstreamPort = await listen(upstreamHttp),
      bridgeHttp = createServer();
    servers.push(bridgeHttp);
    installProjectWebSocketBridge(
      { httpServer: bridgeHttp },
      async () => undefined,
      () => `ws://127.0.0.1:${upstreamPort}/ws/sync?secret=server-only`,
    );
    const bridgePort = await listen(bridgeHttp),
      browserUrl = `ws://127.0.0.1:${bridgePort}/__hotsheet/project-api/project/ws/sync`;
    expect(browserUrl).not.toContain('secret');
    const client = new WebSocket(browserUrl),
      frames: string[] = [];
    client.on('message', (data) => frames.push(webSocketRawText(data)));
    await once(client, 'close');
    expect(frames).toHaveLength(2);
    expect(JSON.parse(defined(frames[0]))).toMatchObject({ cursor: 1, kind: 'created' });
    expect(frames[1]).toBe('overflow');
    expect(upstreamUrl).toBe('/ws/sync?secret=server-only');
  });

  it('uses one upstream for two checkouts and routes each store to its project', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp });
    servers.push(upstream, upstreamHttp);
    const upstreams = new Set<WebSocket>(),
      targets: string[] = [];
    upstream.on('connection', (socket, request) => {
      upstreams.add(socket);
      targets.push(request.url ?? '');
      socket.on('close', () => upstreams.delete(socket));
    });
    const upstreamPort = await listen(upstreamHttp),
      bridgeHttp = createServer();
    servers.push(bridgeHttp);
    installProjectWebSocketBridge(
      { httpServer: bridgeHttp },
      () => undefined,
      (project, client) =>
        `ws://127.0.0.1:${upstreamPort}/ws/sync?secret=server-only&checkout=${encodeURIComponent(project)}&client=${client}`,
      (project) => [project],
    );
    const bridgePort = await listen(bridgeHttp),
      browser = new WebSocket(`ws://127.0.0.1:${bridgePort}${CHANGE_WS_MUX_PATH}`),
      frames: ChangeWsMessage[] = [];
    browser.on('message', (data) => {
      frames.push(JSON.parse(webSocketRawText(data)) as ChangeWsMessage);
    });
    await once(browser, 'open');
    browser.send(JSON.stringify({ version: 2, type: 'subscribe', project: 'a', client: 'tab', subscription: 1 }));
    browser.send(JSON.stringify({ version: 2, type: 'subscribe', project: 'b', client: 'tab', subscription: 2 }));
    await vi.waitFor(() => {
      expect(frames.filter((frame) => frame.type === 'subscribed')).toHaveLength(2);
    });
    expect(
      frames
        .filter((frame) => frame.type === 'subscribed')
        .map((frame) => frame.subscription)
        .sort(),
    ).toEqual([1, 2]);
    await vi.waitFor(() => {
      expect(upstreams.size).toBe(1);
    });
    expect(
      targets.some(
        (target) => new URL(target, 'http://localhost').searchParams.getAll('checkout').sort().join() === 'a,b',
      ),
    ).toBe(true);
    const [shared] = upstreams;
    defined(shared).send('{"cursor":1,"store":"a","kind":"created","id":"1","slug":"HS2-A"}');
    defined(shared).send('{"cursor":9,"store":"b","kind":"created","id":"9","slug":"HS2-B"}');
    await vi.waitFor(() => {
      expect(frames.filter((frame) => frame.type === 'event')).toHaveLength(2);
    });
    expect(
      frames
        .filter((frame) => frame.type === 'event')
        .map((frame) => frame.project)
        .sort(),
    ).toEqual(['a', 'b']);
    expect(
      frames
        .filter((frame) => frame.type === 'event')
        .map((frame) => frame.subscription)
        .sort(),
    ).toEqual([1, 2]);
    browser.send(JSON.stringify({ version: 2, type: 'unsubscribe', project: 'a', client: 'tab', subscription: 1 }));
    await vi.waitFor(() => {
      expect([...upstreams].some((socket) => socket !== shared)).toBe(true);
    });
    await vi.waitFor(() => {
      expect(upstreams.size).toBe(1);
    });
    const [remaining] = upstreams;
    expect(new URL(targets.at(-1)!, 'http://localhost').searchParams.getAll('checkout')).toEqual(['b']);
    defined(remaining).send('{"cursor":10,"store":"b","kind":"changed","id":"9","slug":"HS2-B"}');
    await vi.waitFor(() => {
      expect(frames.filter((frame) => frame.type === 'event')).toHaveLength(3);
    });
    expect(frames.at(-1)).toMatchObject({ project: 'b', type: 'event' });
    browser.close();
    await once(browser, 'close');
  });

  it('delivers overflow before closing each affected shared subscription (HS2-8H4ZTX)', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp }),
      bridgeHttp = createServer(),
      upstreams = new Map<WebSocket, string[]>();
    servers.push(upstream, upstreamHttp, bridgeHttp);
    upstream.on('connection', (socket, request) => {
      upstreams.set(socket, new URL(request.url ?? '/', 'http://localhost').searchParams.getAll('checkout'));
      socket.on('close', () => upstreams.delete(socket));
    });
    const upstreamPort = await listen(upstreamHttp);
    installProjectWebSocketBridge(
      { httpServer: bridgeHttp },
      () => undefined,
      (project, client) => `ws://127.0.0.1:${upstreamPort}/ws/sync?checkout=${project}&client=${client}`,
      (project) => [project],
    );
    const bridgePort = await listen(bridgeHttp),
      browser = new WebSocket(`ws://127.0.0.1:${bridgePort}${CHANGE_WS_MUX_PATH}`),
      frames: ChangeWsMessage[] = [],
      subscriptions = [
        ['a', 1],
        ['b', 2],
      ] as const;
    browser.on('message', (data) => frames.push(JSON.parse(webSocketRawText(data)) as ChangeWsMessage));
    await once(browser, 'open');
    for (const [project, subscription] of subscriptions) {
      browser.send(JSON.stringify({ version: 2, type: 'subscribe', project, client: 'tab', subscription }));
    }
    await vi.waitFor(() => {
      expect(frames.filter((frame) => frame.type === 'subscribed')).toHaveLength(2);
      expect([...upstreams.values()]).toEqual([['a', 'b']]);
    });
    const [shared] = upstreams.keys();
    defined(shared).send('overflow');
    defined(shared).close();
    await vi.waitFor(() => {
      expect(frames.filter((frame) => frame.type === 'closed')).toHaveLength(2);
    });
    for (const [project, subscription] of subscriptions) {
      expect(frames.filter((frame) => frame.project === project)).toEqual([
        { version: 2, type: 'subscribed', project, client: 'tab', subscription },
        { version: 2, type: 'event', project, client: 'tab', subscription, data: 'overflow' },
        { version: 2, type: 'closed', project, client: 'tab', subscription },
      ]);
    }
    expect(browser.readyState).toBe(WebSocket.OPEN);
    const closed = once(browser, 'close');
    browser.close();
    await closed;
  });

  it('uses current store memberships for live add, relink, remove, and shared-store delivery', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp });
    servers.push(upstream, upstreamHttp);
    const upstreams = new Set<WebSocket>();
    upstream.on('connection', (socket) => upstreams.add(socket));
    const upstreamPort = await listen(upstreamHttp),
      bridgeHttp = createServer(),
      memberships = new Map<string, string[] | undefined>([
        ['a', ['old']],
        ['b', ['shared']],
      ]);
    servers.push(bridgeHttp);
    installProjectWebSocketBridge(
      { httpServer: bridgeHttp },
      () => undefined,
      (project, client) =>
        `ws://127.0.0.1:${upstreamPort}/ws/sync?secret=server-only&checkout=${project}&client=${client}`,
      (project) => memberships.get(project),
    );
    const bridgePort = await listen(bridgeHttp),
      browser = new WebSocket(`ws://127.0.0.1:${bridgePort}${CHANGE_WS_MUX_PATH}`),
      frames: ChangeWsMessage[] = [];
    browser.on('message', (data) => {
      frames.push(JSON.parse(webSocketRawText(data)) as ChangeWsMessage);
    });
    await once(browser, 'open');
    browser.send(JSON.stringify({ version: 2, type: 'subscribe', project: 'a', client: 'tab', subscription: 1 }));
    browser.send(JSON.stringify({ version: 2, type: 'subscribe', project: 'b', client: 'tab', subscription: 2 }));
    await vi.waitFor(() => {
      expect(upstreams.size).toBe(1);
    });
    await vi.waitFor(() => {
      expect(frames.filter((frame) => frame.type === 'subscribed')).toHaveLength(2);
    });
    const [socket] = upstreams,
      deliver = async (store: string, expected: string[]) => {
        const before = frames.filter((frame) => frame.type === 'event').length;
        defined(socket).send(JSON.stringify({ cursor: before + 1, store, kind: 'changed', id: '1', slug: 'HS2-ONE' }));
        await vi.waitFor(() => {
          expect(frames.filter((frame) => frame.type === 'event')).toHaveLength(before + expected.length);
        });
        expect(
          frames
            .filter((frame) => frame.type === 'event')
            .slice(before)
            .map((frame) => frame.project)
            .sort(),
        ).toEqual(expected);
      };
    await deliver('old', ['a']);
    memberships.set('a', ['old', 'shared']);
    await deliver('shared', ['a', 'b']);
    memberships.set('a', undefined);
    memberships.set('b', ['new']);
    await deliver('new', ['a', 'b']);
    memberships.set('a', ['new']);
    await deliver('new', ['a', 'b']);
    memberships.set('a', []);
    await deliver('new', ['b']);
    browser.close();
    await once(browser, 'close');
  });

  it('falls back to individual upstreams when an older server rejects repeated checkout parameters', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ noServer: true });
    servers.push(upstream, upstreamHttp);
    const accepted = new Map<string, WebSocket>(),
      attempted: string[] = [];
    upstreamHttp.on('upgrade', (request, socket, head) => {
      const checkouts = new URL(request.url ?? '/', 'http://localhost').searchParams.getAll('checkout');
      attempted.push(checkouts.join(','));
      if (checkouts.length > 1) {
        socket.end('HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n\r\n');
        return;
      }
      upstream.handleUpgrade(request, socket, head, (client) => upstream.emit('connection', client, request));
    });
    upstream.on('connection', (socket, request) => {
      const project = new URL(request.url ?? '/', 'http://localhost').searchParams.get('checkout') ?? '';
      accepted.set(project, socket);
      socket.on('close', () => {
        if (accepted.get(project) === socket) accepted.delete(project);
      });
    });
    const upstreamPort = await listen(upstreamHttp),
      bridgeHttp = createServer();
    servers.push(bridgeHttp);
    installProjectWebSocketBridge(
      { httpServer: bridgeHttp },
      () => undefined,
      (project, client) => {
        return `ws://127.0.0.1:${upstreamPort}/ws/sync?secret=private&client=${client}&checkout=${project}`;
      },
    );
    const bridgePort = await listen(bridgeHttp),
      browser = new WebSocket(`ws://127.0.0.1:${bridgePort}${CHANGE_WS_MUX_PATH}`),
      frames: ChangeWsMessage[] = [];
    browser.on('message', (data) => {
      frames.push(JSON.parse(webSocketRawText(data)) as ChangeWsMessage);
    });
    await once(browser, 'open');
    browser.send(JSON.stringify({ version: 2, type: 'subscribe', project: 'a', client: 'tab', subscription: 1 }));
    await vi.waitFor(() => {
      expect(frames.some((frame) => frame.type === 'subscribed' && frame.project === 'a')).toBe(true);
    });
    browser.send(JSON.stringify({ version: 2, type: 'subscribe', project: 'b', client: 'tab', subscription: 2 }));
    await vi.waitFor(() => {
      expect(frames.filter((frame) => frame.type === 'subscribed')).toHaveLength(2);
    });
    expect(attempted).toContain('a,b');
    await vi.waitFor(() => {
      expect([...accepted.keys()].sort()).toEqual(['a', 'b']);
    });
    accepted.get('b')!.send('{"cursor":1,"store":"b","kind":"created","id":"1","slug":"HS2-B"}');
    await vi.waitFor(() => {
      expect(frames.some((frame) => frame.type === 'event' && frame.project === 'b')).toBe(true);
    });
    browser.close();
    await once(browser, 'close');
  });

  it('keeps two tabs of the same project present behind one browser socket', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp });
    servers.push(upstream, upstreamHttp);
    const upstreams = new Map<string, WebSocket>();
    upstream.on('connection', (socket, request) => {
      const client = new URL(request.url ?? '/', 'http://localhost').searchParams.get('client') ?? '';
      upstreams.set(client, socket);
      socket.on('close', () => {
        if (upstreams.get(client) === socket) upstreams.delete(client);
      });
    });
    const upstreamPort = await listen(upstreamHttp),
      bridgeHttp = createServer();
    servers.push(bridgeHttp);
    installProjectWebSocketBridge(
      { httpServer: bridgeHttp },
      () => undefined,
      (project, client) => `ws://127.0.0.1:${upstreamPort}/ws/sync?secret=private&checkout=${project}&client=${client}`,
    );
    const bridgePort = await listen(bridgeHttp),
      browser = new WebSocket(`ws://127.0.0.1:${bridgePort}${CHANGE_WS_MUX_PATH}`),
      frames: ChangeWsMessage[] = [];
    browser.on('message', (data) => {
      frames.push(JSON.parse(webSocketRawText(data)) as ChangeWsMessage);
    });
    await once(browser, 'open');
    browser.send(JSON.stringify({ version: 2, type: 'subscribe', project: 'same', client: 'tab-a', subscription: 1 }));
    browser.send(JSON.stringify({ version: 2, type: 'subscribe', project: 'same', client: 'tab-b', subscription: 2 }));
    await vi.waitFor(() => {
      expect(frames.filter((frame) => frame.type === 'subscribed')).toHaveLength(2);
    });
    expect([...upstreams.keys()].sort()).toEqual(['tab-a', 'tab-b']);
    upstreams.get('tab-a')!.send('{"cursor":1,"store":"same","kind":"created","id":"1","slug":"HS2-A"}');
    upstreams.get('tab-b')!.send('{"cursor":2,"store":"same","kind":"created","id":"2","slug":"HS2-B"}');
    await vi.waitFor(() => {
      expect(frames.filter((frame) => frame.type === 'event')).toHaveLength(2);
    });
    expect(
      frames
        .filter((frame) => frame.type === 'event')
        .map((frame) => frame.client)
        .sort(),
    ).toEqual(['tab-a', 'tab-b']);
    browser.send(
      JSON.stringify({ version: 2, type: 'unsubscribe', project: 'same', client: 'tab-a', subscription: 1 }),
    );
    await vi.waitFor(() => {
      expect([...upstreams.keys()]).toEqual(['tab-b']);
    });
    upstreams.get('tab-b')!.send('{"cursor":3,"store":"same","kind":"changed","id":"2","slug":"HS2-B"}');
    await vi.waitFor(() => {
      expect(frames.filter((frame) => frame.type === 'event')).toHaveLength(3);
    });
    expect(frames.at(-1)).toMatchObject({ client: 'tab-b', project: 'same' });
    browser.close();
    await once(browser, 'close');
  });
});

describe('change bridge client build announcement (HS2-KPJWBK)', () => {
  it('announces the served build on subscribed and closed answers, never on events', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp });
    servers.push(upstream, upstreamHttp);
    const upstreams = new Set<WebSocket>();
    upstream.on('connection', (socket) => {
      upstreams.add(socket);
      socket.on('close', () => upstreams.delete(socket));
    });
    const upstreamPort = await listen(upstreamHttp),
      bridgeHttp = createServer();
    servers.push(bridgeHttp);
    installProjectWebSocketBridge(
      { httpServer: bridgeHttp },
      () => undefined,
      // Project "gone" has no session, as after a host restart.
      (project) => (project === 'gone' ? undefined : `ws://127.0.0.1:${upstreamPort}/ws/sync?checkout=${project}`),
      () => undefined,
      () => 'bundle-served',
    );
    const bridgePort = await listen(bridgeHttp),
      browser = new WebSocket(`ws://127.0.0.1:${bridgePort}${CHANGE_WS_MUX_PATH}`),
      frames: ChangeWsMessage[] = [];
    browser.on('message', (data) => {
      frames.push(JSON.parse(webSocketRawText(data)) as ChangeWsMessage);
    });
    await once(browser, 'open');
    browser.send(JSON.stringify({ version: 2, type: 'subscribe', project: 'a', client: 'tab', subscription: 1 }));
    browser.send(JSON.stringify({ version: 2, type: 'subscribe', project: 'gone', client: 'tab', subscription: 2 }));
    await vi.waitFor(() => {
      expect(frames.map((frame) => frame.type).sort()).toEqual(['closed', 'subscribed']);
    });
    expect(frames.every((frame) => frame.type !== 'event' && frame.client_build === 'bundle-served')).toBe(true);
    await vi.waitFor(() => {
      expect(upstreams.size).toBe(1);
    });
    defined([...upstreams][0]).send('{"cursor":1,"kind":"created","id":"1","slug":"HS2-A"}');
    await vi.waitFor(() => {
      expect(frames.some((frame) => frame.type === 'event')).toBe(true);
    });
    expect(frames.find((frame) => frame.type === 'event')).not.toHaveProperty('client_build');
    browser.close();
    await once(browser, 'close');
  });

  it('omits the field when the host does not know its build', async () => {
    const bridgeHttp = createServer();
    servers.push(bridgeHttp);
    installProjectWebSocketBridge(
      { httpServer: bridgeHttp },
      () => undefined,
      () => undefined,
    );
    const bridgePort = await listen(bridgeHttp),
      browser = new WebSocket(`ws://127.0.0.1:${bridgePort}${CHANGE_WS_MUX_PATH}`),
      frames: Record<string, unknown>[] = [];
    browser.on('message', (data) => {
      frames.push(JSON.parse(webSocketRawText(data)) as Record<string, unknown>);
    });
    await once(browser, 'open');
    browser.send(JSON.stringify({ version: 2, type: 'subscribe', project: 'a', client: 'tab', subscription: 1 }));
    await vi.waitFor(() => {
      expect(frames).toHaveLength(1);
    });
    expect(frames[0]).toEqual({ version: 2, type: 'closed', client: 'tab', project: 'a', subscription: 1 });
    browser.close();
    await once(browser, 'close');
  });
});

describe('channel welcome client build (HS2-00JF6R)', () => {
  it('adds the served build to only the first frame of a channel socket when it is the welcome', async () => {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp });
    servers.push(upstream, upstreamHttp);
    upstream.on('connection', (socket) => {
      socket.send(JSON.stringify({ type: 'welcome', protocol: 1, epoch: 'C1', seq: 0, heartbeat_ms: 20_000 }));
      socket.send(JSON.stringify({ type: 'welcome', protocol: 1, epoch: 'C1', seq: 0, heartbeat_ms: 20_000 }));
      socket.send(JSON.stringify({ type: 'heartbeat', seq: 0 }));
    });
    const upstreamPort = await listen(upstreamHttp),
      bridgeHttp = createServer();
    servers.push(bridgeHttp);
    installProjectWebSocketBridge(
      { httpServer: bridgeHttp },
      () => undefined,
      () => `ws://127.0.0.1:${upstreamPort}/ws/sync?secret=server-only&checkout=p`,
      () => undefined,
      () => 'bundle-served',
    );
    const bridgePort = await listen(bridgeHttp),
      browser = new WebSocket(`ws://127.0.0.1:${bridgePort}/__hotsheet/project-api/p/rt/tickets/ws`),
      frames: Record<string, unknown>[] = [];
    browser.on('message', (data) => {
      frames.push(JSON.parse(webSocketRawText(data)) as Record<string, unknown>);
    });
    await vi.waitFor(() => {
      expect(frames).toHaveLength(3);
    });
    expect(frames[0]).toMatchObject({ type: 'welcome', client_build: 'bundle-served' });
    expect(frames[1]).not.toHaveProperty('client_build');
    expect(frames[2]).toEqual({ type: 'heartbeat', seq: 0 });
    browser.close();
    await once(browser, 'close');
  });

  it('leaves other frames, unknown builds and malformed text unchanged', () => {
    const welcome = '{"type":"welcome","protocol":1}';
    expect(withRealtimeClientBuild(welcome, 'b1')).toBe('{"type":"welcome","protocol":1,"client_build":"b1"}');
    expect(withRealtimeClientBuild(welcome, undefined)).toBeUndefined();
    expect(withRealtimeClientBuild(welcome, '')).toBeUndefined();
    expect(withRealtimeClientBuild('{"type":"heartbeat","seq":1}', 'b1')).toBeUndefined();
    expect(withRealtimeClientBuild('[1]', 'b1')).toBeUndefined();
    expect(withRealtimeClientBuild('null', 'b1')).toBeUndefined();
    expect(withRealtimeClientBuild('not json', 'b1')).toBeUndefined();
  });
});

describe('channel mux bridge (HS2-BR87BQ)', () => {
  /** A real upstream channel server that records each socket's URL and frames, and answers `hello`. */
  async function channelUpstream() {
    const upstreamHttp = createServer(),
      upstream = new WebSocketServer({ server: upstreamHttp });
    servers.push(upstream, upstreamHttp);
    const connections: Array<{ url: string; socket: WebSocket; frames: string[] }> = [];
    upstream.on('connection', (socket, request) => {
      const connection = { url: request.url ?? '', socket, frames: [] as string[] };
      connections.push(connection);
      socket.on('message', (data) => {
        const text = webSocketRawText(data);
        connection.frames.push(text);
        if ((JSON.parse(text) as { type?: string }).type === 'hello')
          socket.send(JSON.stringify({ type: 'welcome', protocol: 1, epoch: 'C1', seq: 0, heartbeat_ms: 20_000 }));
      });
    });
    return { port: await listen(upstreamHttp), connections };
  }

  async function muxBridge(upstreamPort: number) {
    const bridgeHttp = createServer();
    servers.push(bridgeHttp);
    installProjectWebSocketBridge(
      { httpServer: bridgeHttp },
      () => undefined,
      (project) =>
        project === 'missing'
          ? undefined
          : `ws://127.0.0.1:${upstreamPort}/ws/sync?secret=server-only&checkout=${project}`,
      () => undefined,
      () => 'bundle-served',
    );
    const port = await listen(bridgeHttp);
    const browser = new WebSocket(`ws://127.0.0.1:${port}/__hotsheet/channel-mux/ws`),
      frames: Array<Record<string, unknown>> = [];
    // Teardown ends the browser socket first, so the bridge's server can close.
    servers.unshift({
      close: (callback) => {
        browser.terminate();
        callback();
      },
    });
    browser.on('message', (data) => {
      frames.push(JSON.parse(webSocketRawText(data)) as Record<string, unknown>);
    });
    await once(browser, 'open');
    return {
      browser,
      frames,
      send: (command: unknown) => {
        browser.send(JSON.stringify(command));
      },
    };
  }

  it('pipes each virtual socket to its own upstream, resolved like a direct channel upgrade', async () => {
    expect(isProjectWebSocketPath('/__hotsheet/channel-mux/ws')).toBe(true);
    const upstream = await channelUpstream();
    const { browser, frames, send } = await muxBridge(upstream.port);
    send({ version: 1, type: 'open', id: 1, path: '/__hotsheet/project-api/p/rt/tickets/ws?client=tab-1' });
    send({ version: 1, type: 'open', id: 2, path: '/__hotsheet/project-api/p/rt/tickets/ws?client=tab-2' });
    send({ version: 1, type: 'open', id: 3, path: '/__hotsheet/project-api/q/rt/host/ws' });
    // Sent before the upstream opens: held, then delivered in order.
    send({ version: 1, type: 'send', id: 1, data: '{"type":"hello","protocol":1}' });
    await vi.waitFor(() => {
      expect(
        frames
          .filter((frame) => frame.type === 'opened')
          .map((frame) => frame.id)
          .sort(),
      ).toEqual([1, 2, 3]);
    });
    // Each tab keeps its own scoped upstream, so its presence lease and checkout scope stay its own.
    expect(upstream.connections.map((connection) => connection.url).sort()).toEqual([
      '/rt/host/ws?secret=server-only&checkout=q',
      '/rt/tickets/ws?secret=server-only&checkout=p&scope=checkout&client=tab-1',
      '/rt/tickets/ws?secret=server-only&checkout=p&scope=checkout&client=tab-2',
    ]);
    await vi.waitFor(() => {
      expect(frames.find((frame) => frame.type === 'message' && frame.id === 1)).toBeDefined();
    });
    // The first upstream frame is the welcome, which names the served client build (HS2-00JF6R).
    const welcome = defined(frames.find((frame) => frame.type === 'message' && frame.id === 1));
    expect(JSON.parse(welcome.data as string)).toMatchObject({ type: 'welcome', client_build: 'bundle-served' });
    expect(frames.some((frame) => frame.type === 'message' && frame.id !== 1)).toBe(false);
    browser.close();
    await vi.waitFor(() => {
      expect(upstream.connections.every((connection) => connection.socket.readyState === WebSocket.CLOSED)).toBe(true);
    });
  });

  it('closes one virtual socket either way without touching the others', async () => {
    const upstream = await channelUpstream();
    const { frames, send } = await muxBridge(upstream.port);
    send({ version: 1, type: 'open', id: 1, path: '/__hotsheet/project-api/p/rt/host/ws' });
    send({ version: 1, type: 'open', id: 2, path: '/__hotsheet/project-api/p/rt/terminal/ws' });
    await vi.waitFor(() => {
      expect(upstream.connections).toHaveLength(2);
      expect(frames.filter((frame) => frame.type === 'opened')).toHaveLength(2);
    });
    const byPath = (path: string) =>
      defined(upstream.connections.find((connection) => connection.url.startsWith(path)));
    // The browser closes socket 1: only its upstream closes.
    send({ version: 1, type: 'close', id: 1 });
    await vi.waitFor(() => {
      expect(byPath('/rt/host/ws').socket.readyState).toBe(WebSocket.CLOSED);
    });
    expect(byPath('/rt/terminal/ws').socket.readyState).toBe(WebSocket.OPEN);
    // A send for the closed socket never reaches an upstream.
    send({ version: 1, type: 'send', id: 1, data: '{"type":"hello"}' });
    // The upstream closes socket 2 with an application code, which the browser learns.
    byPath('/rt/terminal/ws').socket.close(4001, 'ended');
    await vi.waitFor(() => {
      expect(frames.find((frame) => frame.type === 'closed' && frame.id === 2)).toEqual({
        version: 1,
        type: 'closed',
        id: 2,
        code: 4001,
        reason: 'ended',
      });
    });
    expect(byPath('/rt/host/ws').frames).toEqual([]);
    expect(frames.some((frame) => frame.type === 'closed' && frame.id === 1)).toBe(false);
  });

  it('refuses what a direct upgrade refuses and closes the mux on a malformed command', async () => {
    const upstream = await channelUpstream();
    const { browser, frames, send } = await muxBridge(upstream.port);
    send({ version: 1, type: 'open', id: 1, path: '/__hotsheet/project-api/missing/rt/tickets/ws' });
    send({ version: 1, type: 'open', id: 2, path: '/__hotsheet/project-api/p/terminal-control/c1/rt/host/ws' });
    await vi.waitFor(() => {
      expect(
        frames
          .filter((frame) => frame.type === 'closed')
          .map((frame) => frame.id)
          .sort(),
      ).toEqual([1, 2]);
    });
    expect(upstream.connections).toHaveLength(0);
    const closed = once(browser, 'close');
    send({ version: 1, type: 'open', id: 3, path: '/__hotsheet/project-api/p/ws/sync' });
    const [code] = (await closed) as [number];
    expect(code).toBe(1008);
    expect(upstream.connections).toHaveLength(0);
  });
});
