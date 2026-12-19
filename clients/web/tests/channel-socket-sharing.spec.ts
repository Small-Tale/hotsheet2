import { once } from 'node:events';
import { createServer } from 'node:http';
import type { Duplex } from 'node:stream';

import { expect, type Page, test } from '@playwright/test';
import WebSocket from 'ws';

import { installProjectWebSocketBridge } from '../src/terminal-ws-bridge';
import { desktopApp } from './desktop-draft-files-fixture';
import { openUpstreamSocket, realTicketServer } from './real-ticket-server';
import { startScreenOpenProject, waitForStartScreen } from './start-screen';

// HS2-BR87BQ (docs/40 §40.20): real-time channel sockets share one browser socket per web host, across
// tabs through the change-stream SharedWorker and per tab without it. Each channel keeps its own scoped
// upstream, so the tab's presence and checkout scope are its own. The web host's real bridge code runs
// here against the real server; only synthetic tickets are written.

const MUX_PATH = '/__hotsheet/channel-mux/ws';

/** The real web host bridge for one real server, counting and holding its browser mux sockets. */
async function realBridge(server: { url: string; secret: string; checkoutId: string }) {
  const http = createServer();
  installProjectWebSocketBridge(
    { httpServer: http },
    () => undefined,
    (project) => {
      if (project !== server.checkoutId) return undefined;
      const target = new URL('/ws/sync', server.url);
      target.protocol = 'ws:';
      target.searchParams.set('secret', server.secret);
      target.searchParams.set('checkout', project);
      return target.toString();
    },
  );
  const muxSockets: Duplex[] = [];
  http.on('upgrade', (request, socket: Duplex) => {
    if (new URL(request.url ?? '/', 'http://localhost').pathname === MUX_PATH) muxSockets.push(socket);
  });
  http.listen(0, '127.0.0.1');
  await once(http, 'listening');
  const address = http.address();
  if (!address || typeof address === 'string') throw new Error('The bridge did not bind a port.');
  return {
    origin: `http://127.0.0.1:${String(address.port)}`,
    muxSockets,
    live: () => muxSockets.filter((socket) => !socket.destroyed).length,
    close: () =>
      new Promise<void>((resolve) => {
        for (const socket of muxSockets) socket.destroy();
        http.close(() => {
          resolve();
        });
      }),
  };
}

/** Follow the project's scoped tickets channel from `page`, through the production sharing modules. */
async function followTickets(page: Page, bridgeOrigin: string, checkout: string, client: string) {
  await page.evaluate(
    async ({ origin, checkoutId, tab, modules }) => {
      // The dev server serves the production modules the app itself runs.
      const sharing = (await import(modules.sharing)) as typeof import('../src/realtime-channel-sharing');
      const { RealtimeChannel } = (await import(modules.channel)) as typeof import('../src/realtime-channel');
      // The bridge is this test's web host: its address decides the mux the worker connects to.
      const open = sharing.createChannelSocketSharing({ mode: 'shared', pageHref: () => origin });
      const direct = `${origin.replace(/^http/u, 'ws')}/__hotsheet/project-api/${checkoutId}/rt/tickets/ws?client=${tab}`;
      const state = window as unknown as {
        __kinds: string[];
        __welcomes: number;
        __scope: string | undefined;
        __channel: InstanceType<typeof RealtimeChannel>;
      };
      state.__kinds = [];
      state.__welcomes = 0;
      const channel = new RealtimeChannel({
        channel: 'tickets',
        openSocket: () => open(direct),
        poll: () => Promise.reject(new Error('This spec follows the channel on its socket only.')),
      });
      channel.onStatus((status) => {
        if (status === 'open') {
          state.__welcomes += 1;
          state.__scope = channel.checkoutScope;
        }
      });
      channel.subscribe('store:*', {
        onEvent: (event) => {
          state.__kinds.push(String((event.data as { kind?: unknown }).kind));
        },
      });
      state.__channel = channel;
    },
    {
      origin: bridgeOrigin,
      checkoutId: checkout,
      tab: client,
      modules: { sharing: '/src/realtime-channel-sharing.ts', channel: '/src/realtime-channel.ts' },
    },
  );
}

const welcomes = (page: Page) => page.evaluate(() => (window as unknown as { __welcomes: number }).__welcomes);
const created = (page: Page) =>
  page.evaluate(() => (window as unknown as { __kinds: string[] }).__kinds.filter((kind) => kind === 'created').length);

test('HS2-BR87BQ two tabs share one channel socket through the SharedWorker, survive a tab close and reconnect', async ({
  context,
}) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  const bridge = await realBridge(server);
  const first = await context.newPage(),
    second = await context.newPage();
  try {
    for (const page of [first, second]) await page.goto('/');
    const supported = await first.evaluate(() => typeof SharedWorker !== 'undefined');
    test.skip(!supported, 'This browser has no SharedWorker; the per-tab mux spec below covers its fallback.');
    await followTickets(first, bridge.origin, server.checkoutId, 'tab-a');
    await followTickets(second, bridge.origin, server.checkoutId, 'tab-b');
    await expect.poll(() => welcomes(first)).toBe(1);
    await expect.poll(() => welcomes(second)).toBe(1);
    // Both tabs' channels ride one browser socket, and each is bound to the checkout scope.
    expect(bridge.muxSockets).toHaveLength(1);
    for (const page of [first, second])
      expect(await page.evaluate(() => (window as unknown as { __scope?: string }).__scope)).toBe(server.checkoutId);

    await server.request('/tickets', 'POST', { title: 'Synthetic ticket for both tabs' });
    await expect.poll(() => created(first)).toBe(1);
    await expect.poll(() => created(second)).toBe(1);

    // Closing one tab keeps the other tab live. In Chromium the shared socket carries on. WebKit can
    // lose a SharedWorker's socket, without a close event, with the tab that started the worker; the
    // other tab's channel then recovers through its liveness check (two missed heartbeats) and resumes
    // from its cursor, so the write still arrives exactly once.
    await first.close({ runBeforeUnload: true });
    await server.request('/tickets', 'POST', { title: 'Synthetic ticket after a tab closed' });
    await expect.poll(() => created(second), { timeout: 90_000 }).toBe(2);
    await expect.poll(() => bridge.live()).toBe(1);

    // The shared socket drops: the remaining tab's channel reconnects through a new one, resumes its
    // cursor, and receives what was written while it was down exactly once.
    const opened = bridge.muxSockets.length,
      reconnects = await welcomes(second);
    for (const socket of bridge.muxSockets) socket.destroy();
    await server.request('/tickets', 'POST', { title: 'Synthetic ticket while the socket was down' });
    await expect.poll(() => welcomes(second), { timeout: 60_000 }).toBe(reconnects + 1);
    await expect.poll(() => created(second)).toBe(3);
    expect(bridge.muxSockets).toHaveLength(opened + 1);
    expect(bridge.live()).toBe(1);
  } finally {
    await second.close();
    if (!first.isClosed()) await first.close();
    await bridge.close();
    await server.stop();
  }
});

test('HS2-BR87BQ the app runs every channel of a tab on one socket without SharedWorker, through a reconnect', async ({
  context,
  baseURL,
}) => {
  test.setTimeout(180_000);
  // The cross-tab gate is on, but this tab may not use the SharedWorker: it shares sockets itself.
  await context.addInitScript(() => {
    localStorage.setItem('hotsheet.change-stream-worker', 'true');
    localStorage.setItem('hotsheet.change-stream-shared-worker', 'false');
    localStorage.setItem('hotsheet.legacy-change-stream', 'false');
  });
  const app = await desktopApp(context, baseURL!);
  const { server } = app;
  const bridge = await realBridge(server);
  try {
    const page = await app.launch();
    const directChannelSockets: string[] = [];
    let muxSockets = 0,
      active: WebSocket | undefined;
    page.on('websocket', (socket) => {
      const path = new URL(socket.url()).pathname;
      if (/\/rt\/(?:tickets|host|terminal)\/ws$/u.test(path)) directChannelSockets.push(path);
    });
    // The launch origin's host has no upgrade handler; pipe its mux socket to the real bridge.
    await page.routeWebSocket(
      (url) => url.pathname === MUX_PATH,
      (browser) => {
        muxSockets += 1;
        // The helper closes the route when the upstream closes or fails (HS2-N8FTCK).
        const upstream = openUpstreamSocket(browser, `${bridge.origin.replace(/^http/u, 'ws')}${MUX_PATH}`);
        if (!upstream) return;
        active = upstream;
        const ready = new Promise<void>((resolve) => {
          upstream.once('open', resolve);
          upstream.once('close', resolve);
        });
        browser.onMessage(async (message) => {
          await ready;
          if (upstream.readyState === WebSocket.OPEN) upstream.send(message);
        });
        upstream.on('message', (message: Buffer) => {
          browser.send(message.toString('utf8'));
        });
      },
    );
    await waitForStartScreen(page);
    await startScreenOpenProject(page).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
    await expect.poll(() => muxSockets).toBe(1);

    const rows = page.locator('[data-action="select-ticket-row"]');
    const ticket = await server.request<{ id: string }>('/tickets', 'POST', {
      title: 'Synthetic shared-socket ticket',
    });
    await expect(rows.filter({ hasText: 'Synthetic shared-socket ticket' })).toHaveCount(1);

    // The shared socket drops; the channels reconnect through one new socket and resync.
    active?.close();
    await server.request(`/tickets/${ticket.id}`, 'PATCH', { title: 'Synthetic ticket renamed during the drop' });
    await expect.poll(() => muxSockets, { timeout: 60_000 }).toBeGreaterThanOrEqual(2);
    await expect(rows.filter({ hasText: 'Synthetic ticket renamed during the drop' })).toHaveCount(1);
    // No channel ever opened a socket of its own.
    expect(directChannelSockets).toEqual([]);
  } finally {
    await context.unrouteAll({ behavior: 'ignoreErrors' });
    await bridge.close();
    await app.stop();
  }
});
