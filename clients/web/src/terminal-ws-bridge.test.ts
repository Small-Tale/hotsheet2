import { EventEmitter, on, once } from 'node:events';
import { createServer, type IncomingMessage } from 'node:http';
import { type Duplex, PassThrough } from 'node:stream';

import { afterEach, describe, expect, it, vi } from 'vitest';
import WebSocket, { WebSocketServer } from 'ws';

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

  it('routes a terminal attach to its resolver and no longer serves the removed /ws/sync path (HS2-AD0BXV)', async () => {
    const terminal = vi.fn(async (project: string, id: string) => `terminal:${project}:${id}`),
      channel = vi.fn(async (project: string) => `ws://server.invalid/rt/tickets/ws?checkout=${project}`);
    await expect(
      browserProjectWebSocketTarget('/__hotsheet/project-api/project%20one/terminals/main/attach', terminal, channel),
    ).resolves.toBe('terminal:project one:main');
    expect(
      await browserProjectWebSocketTarget(
        '/__hotsheet/project-api/project%20one/ws/sync?client=tab-1',
        terminal,
        channel,
      ),
    ).toBeUndefined();
    expect(channel).not.toHaveBeenCalled();
    expect(isProjectWebSocketPath('/__hotsheet/project-api/p/ws/sync?client=c')).toBe(false);
    expect(isProjectWebSocketPath('/__hotsheet/change-mux/ws')).toBe(false);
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
      sync = vi.fn(() => `ws://127.0.0.1:${upstreamPort}/rt/tickets/ws?secret=server-only&checkout=p`);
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
    const session = () => 'ws://127.0.0.1:1/rt/tickets/ws?secret=server-only&checkout=p';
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
        () => 'ws://127.0.0.1:1/rt/tickets/ws?secret=server-only',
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
      '/__hotsheet/project-api/closed/rt/tickets/ws',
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
    expect(isProjectWebSocketPath('/__hotsheet/project-api/p/rt/tickets/ws?client=c')).toBe(true);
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
    httpServer.emit('upgrade', { url: '/__hotsheet/project-api/p/rt/tickets/ws' }, projectSocket, Buffer.alloc(0));
    httpServer.emit('upgrade', { url: '/vite-hmr' }, foreignSocket, Buffer.alloc(0));
    // Node's HTTP server leaves upgraded sockets without an error listener; a reset while the target
    // is still resolving used to throw out of the dev server's event loop.
    expect(() =>
      projectSocket.emit('error', Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' })),
    ).not.toThrow();
    expect(projectSocket.destroyed).toBe(true);
    // A resolve that settles after the reset neither writes to nor upgrades the dead socket.
    finishResolve('ws://127.0.0.1:1/rt/tickets/ws');
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(foreignSocket.listenerCount('error')).toBe(0);
    foreignSocket.destroy();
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
      () => `ws://127.0.0.1:${upstreamPort}/rt/tickets/ws?secret=server-only&checkout=p`,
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
          : `ws://127.0.0.1:${upstreamPort}/rt/tickets/ws?secret=server-only&checkout=${project}`,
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
