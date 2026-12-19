import { once } from 'node:events';
import { createServer } from 'node:http';

import { expect, type Page, test } from '@playwright/test';
import WebSocket, { type RawData, WebSocketServer } from 'ws';

import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { installProjects, openBothProjects, projects } from './change-stream-project-fixture';
import { projectTab } from './open-mocked-project';
import { ticketChangeEvent } from './server-event-fixtures';

/** The text of one upstream WebSocket frame. */
const frameText = (raw: RawData) =>
  Array.isArray(raw)
    ? Buffer.concat(raw).toString('utf8')
    : Buffer.isBuffer(raw)
      ? raw.toString('utf8')
      : Buffer.from(raw).toString('utf8');

test('two tabs share one bridge socket but keep independent project streams (HS2-NP7R42)', async ({
  page,
  context,
}) => {
  const upstreamHttp = createServer(),
    upstream = new WebSocketServer({ server: upstreamHttp });
  upstreamHttp.listen(0, '127.0.0.1');
  await once(upstreamHttp, 'listening');
  const address = upstreamHttp.address();
  if (!address || typeof address === 'string') throw new Error('Missing socket address.');
  const endpoint = `127.0.0.1:${address.port}`;
  const commands: Array<{ type: string; client: string; project: string; subscription: number }> = [];
  const connected = new Set<WebSocket>();
  upstream.on('connection', (socket) => {
    connected.add(socket);
    socket.on('close', () => connected.delete(socket));
    socket.on('message', (raw) => {
      const command = JSON.parse(frameText(raw)) as (typeof commands)[number];
      commands.push(command);
      if (command.type === 'subscribe')
        socket.send(
          JSON.stringify({
            version: 2,
            type: 'subscribed',
            client: command.client,
            project: command.project,
            subscription: command.subscription,
          }),
        );
    });
  });
  const second = await context.newPage();
  const connect = async (tab: Page, clientId: string) => {
    await tab.goto('/');
    await tab.evaluate(
      async ({ endpoint: target, clientId: client }) => {
        const worker = new SharedWorker(new URL('/tests/fixtures/change-stream-shared-harness.ts', location.href), {
          type: 'module',
          name: 'hotsheet-shared-harness',
        });
        const state = window as Window & { __sharedPort?: MessagePort; __sharedFrames?: unknown[] };
        state.__sharedPort = worker.port;
        state.__sharedFrames = [];
        worker.port.addEventListener('message', (event) => state.__sharedFrames!.push(event.data));
        worker.port.start();
        worker.port.postMessage({ type: 'hello', protocol: 1 });
        await new Promise<void>((resolve) => {
          const ready = (event: MessageEvent) => {
            if (event.data?.type !== 'ready') return;
            worker.port.removeEventListener('message', ready);
            resolve();
          };
          worker.port.addEventListener('message', ready);
        });
        worker.port.postMessage({
          type: 'open',
          project: 'same',
          generation: 1,
          apiUrl: `http://${target}/__hotsheet/project-api/same`,
          webSocketUrl: `ws://${target}/__hotsheet/project-api/same/ws/sync?client=${client}`,
          changeMuxUrl: `http://${target}/__hotsheet/change-mux/poll`,
          clientId: client,
        });
      },
      { endpoint, clientId },
    );
  };
  try {
    await connect(page, 'tab-a');
    await connect(second, 'tab-b');
    await expect.poll(() => commands.filter((command) => command.type === 'subscribe').length).toBe(2);
    expect(connected.size).toBe(1);
    const subscriptions = commands.filter((command) => command.type === 'subscribe');
    const send = (client: string, cursor: number) => {
      const subscription = subscriptions.find((item) => item.client === client)!;
      defined([...connected][0]).send(
        JSON.stringify({
          version: 2,
          type: 'event',
          client,
          project: 'same',
          subscription: subscription.subscription,
          data: JSON.stringify({
            cursor,
            ...ticketChangeEvent('changed', {
              connection_id: 'same',
              native_id: String(cursor),
              slug: `HS2-${cursor}`,
            }),
          }),
        }),
      );
    };
    send('tab-b', 1);
    await expect
      .poll(() =>
        second.evaluate(
          () =>
            (window as Window & { __sharedFrames?: Array<{ type?: string }> }).__sharedFrames?.filter(
              (frame) => frame.type === 'batch',
            ).length ?? 0,
        ),
      )
      .toBe(1);
    expect(
      await page.evaluate(
        () =>
          (window as Window & { __sharedFrames?: Array<{ type?: string }> }).__sharedFrames?.filter(
            (frame) => frame.type === 'batch',
          ).length ?? 0,
      ),
    ).toBe(0);
    await page.evaluate(() =>
      (window as Window & { __sharedPort?: MessagePort }).__sharedPort?.postMessage({ type: 'dispose' }),
    );
    await expect
      .poll(() => commands.some((command) => command.type === 'unsubscribe' && command.client === 'tab-a'))
      .toBe(true);
    expect(connected.size).toBe(1);
    await second.evaluate(() =>
      (window as Window & { __sharedPort?: MessagePort }).__sharedPort?.postMessage({
        type: 'ack',
        project: 'same',
        generation: 1,
        seq: 1,
      }),
    );
    send('tab-b', 2);
    await expect
      .poll(() =>
        second.evaluate(
          () =>
            (window as Window & { __sharedFrames?: Array<{ type?: string }> }).__sharedFrames?.filter(
              (frame) => frame.type === 'batch',
            ).length ?? 0,
        ),
      )
      .toBe(2);
    await second.evaluate(() =>
      (window as Window & { __sharedPort?: MessagePort }).__sharedPort?.postMessage({ type: 'dispose' }),
    );
    await expect.poll(() => connected.size).toBe(0);
  } finally {
    await second.close();
    for (const socket of connected) socket.terminate();
    await new Promise<void>((resolve) => {
      upstream.close(() => {
        resolve();
      });
    });
    await new Promise<void>((resolve) => {
      upstreamHttp.close(() => {
        resolve();
      });
    });
  }
});

test('two tabs share one long poll for the same project with client-scoped answers (HS2-NP7R42)', async ({
  page,
  context,
}) => {
  const requests: Array<{ version: number; polls: Array<{ project: string; client: string }> }> = [];
  const server = createServer((request, response) => {
    response.setHeader('Access-Control-Allow-Origin', '*');
    response.setHeader('Access-Control-Allow-Methods', 'POST, OPTIONS');
    response.setHeader('Access-Control-Allow-Headers', 'Content-Type');
    if (request.method === 'OPTIONS') {
      response.writeHead(204).end();
      return;
    }
    void (async () => {
      let body = '';
      for await (const chunk of request) body += String(chunk);
      const parsed = JSON.parse(body) as (typeof requests)[number];
      requests.push(parsed);
      if (parsed.polls.length !== 2) return;
      response.writeHead(200, { 'Content-Type': 'application/json' });
      response.end(
        JSON.stringify({
          version: 2,
          results: parsed.polls.map((poll) => ({
            project: poll.project,
            client: poll.client,
            status: 200,
            body: { cursor: poll.client === 'tab-a' ? 1 : 2, overflow: false, events: [] },
          })),
        }),
      );
    })();
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const address = server.address();
  if (!address || typeof address === 'string') throw new Error('Missing poll address.');
  const endpoint = `http://127.0.0.1:${address.port}`;
  const second = await context.newPage();
  const connect = async (tab: Page, client: string) => {
    await tab.goto('/');
    await tab.evaluate(
      async ({ endpoint: target, client }) => {
        const worker = new SharedWorker(
          new URL('/tests/fixtures/change-stream-shared-poll-harness.ts', location.href),
          {
            type: 'module',
            name: 'hotsheet-shared-poll-harness',
          },
        );
        const state = window as Window & { __sharedPort?: MessagePort; __sharedFrames?: unknown[] };
        state.__sharedPort = worker.port;
        state.__sharedFrames = [];
        worker.port.addEventListener('message', (event) => state.__sharedFrames!.push(event.data));
        worker.port.start();
        worker.port.postMessage({ type: 'hello', protocol: 1 });
        await new Promise<void>((resolve) => {
          const ready = (event: MessageEvent) => {
            if (event.data?.type !== 'ready') return;
            worker.port.removeEventListener('message', ready);
            resolve();
          };
          worker.port.addEventListener('message', ready);
        });
        worker.port.postMessage({
          type: 'open',
          project: 'same',
          generation: 1,
          apiUrl: `${target}/__hotsheet/project-api/same`,
          changeMuxUrl: `${target}/__hotsheet/change-mux/poll`,
          clientId: client,
        });
      },
      { endpoint, client },
    );
  };
  try {
    await connect(page, 'tab-a');
    await connect(second, 'tab-b');
    await expect.poll(() => requests.some((request) => request.polls.length === 2)).toBe(true);
    const shared = requests.find((request) => request.polls.length === 2)!;
    expect(shared.version).toBe(2);
    expect(shared.polls).toEqual([
      { project: 'same', client: 'tab-a', timeout_ms: expect.any(Number) },
      { project: 'same', client: 'tab-b', timeout_ms: expect.any(Number) },
    ]);
    const cursor = (tab: Page) =>
      tab.evaluate(
        () =>
          (
            window as Window & { __sharedFrames?: Array<{ type?: string; response?: { cursor: number } }> }
          ).__sharedFrames?.find((frame) => frame.type === 'batch')?.response?.cursor,
      );
    await expect.poll(() => cursor(page)).toBe(1);
    await expect.poll(() => cursor(second)).toBe(2);
  } finally {
    await page.evaluate(() =>
      (window as Window & { __sharedPort?: MessagePort }).__sharedPort?.postMessage({ type: 'dispose' }),
    );
    await second.evaluate(() =>
      (window as Window & { __sharedPort?: MessagePort }).__sharedPort?.postMessage({ type: 'dispose' }),
    );
    await second.close();
    server.closeAllConnections();
    await new Promise<void>((resolve) => {
      server.close(() => {
        resolve();
      });
    });
  }
});

type SharedWorkerPageLifecycle = { heartbeats: number; replies: number; disposes: number; closes: number };

/** HS2-H7YXY3: observe the shipped worker's real port and forward every native call. */
async function observeSharedWorkerPagePort(page: Page) {
  await page.addInitScript(() => {
    const lifecycle: SharedWorkerPageLifecycle = { heartbeats: 0, replies: 0, disposes: 0, closes: 0 };
    Object.assign(window, { __sharedWorkerPageLifecycle: lifecycle });
    const NativeSharedWorker = window.SharedWorker;
    window.SharedWorker = class extends NativeSharedWorker {
      constructor(url: string | URL, options?: string | WorkerOptions) {
        super(url, options);
        if (typeof options !== 'object' || options.name !== 'hotsheet-change-stream') return;
        const { port } = this,
          nativePost = port.postMessage.bind(port),
          nativeClose = port.close.bind(port);
        // Only the change stream's own port, which greets the worker with `hello`. The same worker
        // also relays channel sockets on ports of their own (HS2-BR87BQ), which this does not count.
        let stream = false;
        port.postMessage = (message: unknown, ...args: unknown[]) => {
          const type = (message as { type?: unknown } | null)?.type;
          if (type === 'hello') stream = true;
          if (stream && type === 'heartbeat') lifecycle.heartbeats += 1;
          if (stream && type === 'dispose') lifecycle.disposes += 1;
          Reflect.apply(nativePost, port, [message, ...args]);
        };
        port.addEventListener('message', (event) => {
          if (stream && (event.data as { type?: unknown } | null)?.type === 'heartbeat') lifecycle.replies += 1;
        });
        port.close = () => {
          if (stream) lifecycle.closes += 1;
          nativeClose();
        };
      }
    };
  });
  return () =>
    page.evaluate(
      () =>
        (window as Window & { __sharedWorkerPageLifecycle?: SharedWorkerPageLifecycle }).__sharedWorkerPageLifecycle!,
    );
}

/**
 * HS2-H14QD4: the shipped app in two tabs streams through one SharedWorker, whose bridge socket
 * relays the host's client build to both tabs' newer-version notice, including a tab that connects
 * after the announcement. Playwright cannot route a SharedWorker's requests, so the projects
 * advertise a change bridge on this test's own host: a genuine long-poll mux and its WebSocket.
 */
test('a SharedWorker bridge socket relays the host client build to every tab, including a later one (HS2-H14QD4)', async ({
  page,
  context,
}) => {
  const upgrades: string[] = [];
  const subscribes: Array<{ client: string; project: string }> = [];
  const unsubscribes: typeof subscribes = [];
  const connected = new Set<WebSocket>();
  let servedBuild = '';
  const host = createServer((request, response) => {
    response.setHeader('Access-Control-Allow-Origin', '*');
    response.setHeader('Access-Control-Allow-Methods', 'POST, OPTIONS');
    response.setHeader('Access-Control-Allow-Headers', 'Content-Type');
    if (request.method === 'OPTIONS') {
      response.writeHead(204).end();
      return;
    }
    void (async () => {
      let body = '';
      for await (const chunk of request) body += String(chunk);
      const { polls } = JSON.parse(body) as {
        polls: Array<{ project: string; client: string; since?: number; timeout_ms: number }>;
      };
      // A genuine long poll: an idle replay stays pending until its bounded timeout.
      if (polls.every((poll) => poll.since !== undefined && poll.timeout_ms > 0))
        await new Promise((resolve) => setTimeout(resolve, Math.min(2_000, ...polls.map((poll) => poll.timeout_ms))));
      if (response.destroyed) return;
      response.writeHead(200, { 'Content-Type': 'application/json' });
      response.end(
        JSON.stringify({
          version: 2,
          results: polls.map((poll) => ({
            project: poll.project,
            client: poll.client,
            status: 200,
            body: { cursor: 1, overflow: false, events: [] },
          })),
        }),
      );
    })();
  });
  const bridge = new WebSocketServer({ server: host, path: '/__hotsheet/change-mux/ws' });
  bridge.on('connection', (socket, request) => {
    upgrades.push(request.url ?? '');
    connected.add(socket);
    socket.on('close', () => connected.delete(socket));
    let announced = false;
    socket.on('message', (raw) => {
      const command = JSON.parse(frameText(raw)) as {
        type: string;
        client: string;
        project: string;
        subscription: number;
      };
      if (command.type === 'unsubscribe') unsubscribes.push({ client: command.client, project: command.project });
      if (command.type !== 'subscribe') return;
      subscribes.push({ client: command.client, project: command.project });
      // Only the socket's first answer names the build, so a later tab can learn it only from the
      // SharedWorker hub that already heard it (HS2-WHW3M1).
      socket.send(
        JSON.stringify({
          version: 2,
          type: 'subscribed',
          client: command.client,
          project: command.project,
          subscription: command.subscription,
          ...(announced ? {} : { client_build: servedBuild }),
        }),
      );
      announced = true;
    });
  });
  host.listen(0, '127.0.0.1');
  await once(host, 'listening');
  const address = host.address();
  if (!address || typeof address === 'string') throw new Error('Missing bridge address.');
  const changeMuxPath = `http://127.0.0.1:${address.port}/__hotsheet/change-mux/poll`;
  const dedicatedWorkers: string[] = [];
  const mainThreadBridgeSockets: string[] = [];
  /** One shipped app tab with the change-stream worker on and cross-tab sharing at its default. */
  const openTab = async (tab: Page) => {
    await tab.setViewportSize({ width: 1280, height: 900 });
    await tab.addInitScript(() => {
      localStorage.setItem('hotsheet.change-stream-worker', 'true');
      localStorage.removeItem('hotsheet.change-stream-shared-worker');
      // See `enableWorker` in change-stream-worker.spec.ts (HS2-5598QK).
      localStorage.setItem('hotsheet.change-stream-worker-ready-timeout-ms', '30000');
    });
    tab.on('worker', (worker) => {
      if (worker.url().includes('change-stream')) dedicatedWorkers.push(worker.url());
    });
    // A main-thread fallback's bridge socket would pass through this route; a SharedWorker's does not.
    await tab.routeWebSocket(/\/__hotsheet\/change-mux\/ws(?:\?.*)?$/u, (socket) => {
      mainThreadBridgeSockets.push(socket.url());
      socket.connectToServer();
    });
    if (tab !== page) await installProjects(tab);
    // Registered after the fixture, so it runs first: the projects advertise this test's bridge.
    await tab.route(appRequests, async (route) => {
      const request = route.request(),
        path = new URL(request.url()).pathname;
      if (!/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fallback();
      const root = (request.postDataJSON() as { root: string }).root;
      return route.fulfill({
        status: 201,
        json: { ...(root === projects.beta.root ? projects.beta : projects.alpha), changeMuxPath },
      });
    });
    if (tab === page) {
      await openBothProjects(tab);
      return;
    }
    // A later tab restores the workspace the first tab opened.
    await tab.goto('/');
    await expect(projectTab(tab, 'Beta')).toBeVisible();
    await expect(projectTab(tab, 'Alpha')).toBeVisible();
  };
  const notice = (tab: Page) => tab.locator('[data-component="client-update-notice-banner"]');
  const second = await context.newPage();
  try {
    await second.clock.install();
    const lifecycle = await observeSharedWorkerPagePort(second);
    // The first visit only reads the build stamp, but the full app still starts behind it.
    await installProjects(page);
    await page.goto('/');
    const loaded = await page.locator('meta[name="hotsheet-client-build"]').getAttribute('content');
    expect(loaded).toBeTruthy();
    servedBuild = `${loaded}-newer`;
    await openTab(page);
    await expect(notice(page)).toBeVisible();
    await expect(notice(page)).toContainText('A newer version of Hot Sheet is available');
    await expect.poll(() => subscribes.length).toBe(2);
    // The second tab opens only after the bridge announced its build and joins the same SharedWorker.
    await openTab(second);
    await expect.poll(() => subscribes.length).toBe(4);
    await expect(notice(second)).toBeVisible();
    await expect(notice(second)).toContainText('A newer version of Hot Sheet is available');
    await expect(notice(page)).toBeVisible();
    await second.screenshot({
      path: 'target/visual-captures/hs2-h14qd4-shared-worker-client-update-notice-second-tab-1280.png',
      animations: 'disabled',
    });
    // Both tabs' four project streams share one bridge socket owned by the SharedWorker: no
    // dedicated worker, no main-thread bridge socket, and two distinct tab clients.
    expect(upgrades).toHaveLength(1);
    expect(new Set(subscribes.map((item) => item.client)).size).toBe(2);
    expect(dedicatedWorkers).toEqual([]);
    expect(mainThreadBridgeSockets).toEqual([]);

    // HS2-H7YXY3: the real app page owns heartbeat and disposal for its port.
    const heartbeat = async () => {
      await expect
        .poll(async () => {
          const state = await lifecycle();
          return state.heartbeats - state.replies;
        })
        .toBe(0);
      const before = await lifecycle();
      await second.clock.fastForward(20_000);
      await expect.poll(lifecycle).toEqual({
        ...before,
        heartbeats: before.heartbeats + 1,
        replies: before.replies + 1,
      });
    };
    const hide = (persisted: boolean) =>
      second.evaluate(
        (persisted) => window.dispatchEvent(new PageTransitionEvent('pagehide', { persisted })),
        persisted,
      );
    await heartbeat();
    await hide(true);
    expect(await lifecycle()).toMatchObject({ disposes: 0, closes: 0 });
    await heartbeat();
    expect(unsubscribes).toEqual([]);

    const beforeDispose = await lifecycle();
    await hide(false);
    const disposed = { ...beforeDispose, disposes: 1, closes: 1 };
    await expect.poll(lifecycle).toEqual(disposed);
    await expect
      .poll(() => unsubscribes.slice().sort((a, b) => a.project.localeCompare(b.project)))
      .toEqual(subscribes.slice(2).sort((a, b) => a.project.localeCompare(b.project)));
    expect(connected.size).toBe(1);
    await second.clock.fastForward(20_000);
    expect(await lifecycle()).toEqual(disposed);
  } finally {
    await second.close();
    for (const socket of connected) socket.terminate();
    host.closeAllConnections();
    await new Promise<void>((resolve) => {
      bridge.close(() => {
        resolve();
      });
    });
    await new Promise<void>((resolve) => {
      host.close(() => {
        resolve();
      });
    });
  }
});
