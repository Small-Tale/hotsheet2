import { expect, test } from '@playwright/test';
import WebSocket from 'ws';

import { desktopApp } from './desktop-draft-files-fixture';
import { openUpstreamSocket } from './real-ticket-server';
import { startScreenOpenProject, waitForStartScreen } from './start-screen';

// HS2-X5ARXN (docs/40 §40.19): a write that lands after an open project read its tickets and before
// its tickets channel's `welcome` is in neither: the read missed it and the channel starts after it.
// The scoped welcome names the change-ring position it was served at, so the page replays exactly
// that gap once. Without the legacy change stream the replay rides the tickets channel and the page
// makes no `/ws/` request; with it, the legacy stream keeps owning the check and the shared ring
// ledger still applies the change once. Synthetic tickets only.

for (const legacy of [false, true]) {
  test(`HS2-X5ARXN reconciles a write between the ticket read and the channel welcome once (legacy ${legacy ? 'on' : 'off'})`, async ({
    context,
    baseURL,
  }) => {
    test.setTimeout(120_000);
    if (!legacy)
      await context.addInitScript(() => {
        localStorage.setItem('hotsheet.legacy-change-stream', 'false');
      });
    const app = await desktopApp(context, baseURL!);
    const { server } = app;
    try {
      const page = await app.launch();
      const prefix = `/__hotsheet/project-api/${server.checkoutId}`;
      const legacyRequests: string[] = [];
      const ringReplays: string[] = [];
      let ticketReads = 0;
      page.on('request', (request) => {
        const url = new URL(request.url());
        if (url.pathname.endsWith('/ws/poll') || url.pathname.endsWith('/ws/sync')) legacyRequests.push(url.pathname);
        if (url.pathname === `${prefix}/rt/tickets/poll` && url.searchParams.has('ring_after'))
          ringReplays.push(url.search);
      });
      page.on('response', (response) => {
        const url = new URL(response.url());
        if (
          response.request().method() === 'GET' &&
          url.pathname.startsWith(prefix) &&
          url.pathname.endsWith('/tickets') &&
          response.ok()
        )
          ticketReads++;
      });
      page.on('websocket', (socket) => {
        const path = new URL(socket.url()).pathname;
        if (path.endsWith('/ws/sync') || path === '/__hotsheet/change-mux/ws') legacyRequests.push(path);
      });

      // Bind the channel the way the web host's bridge does (docs/40 §40.15), holding the first
      // `hello` so the server serves the welcome only after the test's write.
      let releaseHello: (() => void) | undefined;
      let helloHeld = false;
      const welcomes: { change_ring?: { epoch: string; cursor: number } }[] = [];
      await page.routeWebSocket(
        (url) => url.pathname === `${prefix}/rt/tickets/ws`,
        (browser) => {
          const client = new URL(browser.url()).searchParams.get('client');
          const wire = new URL('/rt/tickets/ws', server.url);
          wire.protocol = 'ws:';
          wire.searchParams.set('secret', server.secret);
          wire.searchParams.set('checkout', server.checkoutId);
          wire.searchParams.set('scope', 'checkout');
          wire.searchParams.set('client', client ?? '');
          const upstream = openUpstreamSocket(browser, wire);
          if (!upstream) return;
          const ready = new Promise<void>((resolve) => {
            upstream.once('open', resolve);
            upstream.once('close', resolve);
          });
          // The first socket's frames wait for the release, in order; later sockets pass at once.
          const first = !helloHeld;
          let chain = first
            ? new Promise<void>((resolve) => {
                releaseHello = resolve;
              })
            : Promise.resolve();
          browser.onMessage((message) => {
            if (first) helloHeld = true;
            chain = chain.then(async () => {
              await ready;
              if (upstream.readyState === WebSocket.OPEN) upstream.send(message);
            });
          });
          upstream.on('message', (message: Buffer, binary) => {
            if (binary) return;
            const text = message.toString('utf8');
            const parsed = JSON.parse(text) as { type?: string; change_ring?: { epoch: string; cursor: number } };
            if (parsed.type === 'welcome') welcomes.push(parsed);
            browser.send(text);
          });
        },
      );

      await waitForStartScreen(page);
      await startScreenOpenProject(page).click();
      await page.getByRole('button', { name: 'Local Project' }).click();
      await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
      // The project read its tickets, and its channel's hello waits: the gap is open.
      await expect.poll(() => ticketReads).toBeGreaterThan(0);
      await expect.poll(() => helloHeld).toBe(true);
      const readsBefore = ticketReads;

      const rows = page.locator('[data-action="select-ticket-row"]');
      const title = `Synthetic ticket written in the handshake gap (legacy ${legacy ? 'on' : 'off'})`;
      await server.request('/tickets', 'POST', { title });
      releaseHello?.();
      await expect.poll(() => welcomes.length).toBe(1);
      expect(welcomes[0]?.change_ring?.cursor, 'the scoped welcome names its ring position').toBeGreaterThan(0);
      await expect(rows.filter({ hasText: title })).toHaveCount(1);
      // Reconciled once: one collection read for the gap.
      await expect.poll(() => ticketReads - readsBefore).toBe(1);

      // A later write arrives live on the open streams, with no further gap replay.
      const later = `Synthetic ticket written after the welcome (legacy ${legacy ? 'on' : 'off'})`;
      await server.request('/tickets', 'POST', { title: later });
      await expect(rows.filter({ hasText: later })).toHaveCount(1);
      await expect(rows.filter({ hasText: title })).toHaveCount(1);
      if (legacy) expect(ringReplays).toEqual([]);
      else {
        expect(ringReplays).toHaveLength(1);
        expect(legacyRequests).toEqual([]);
      }
    } finally {
      await context.unrouteAll({ behavior: 'ignoreErrors' });
      await app.stop();
    }
  });
}
