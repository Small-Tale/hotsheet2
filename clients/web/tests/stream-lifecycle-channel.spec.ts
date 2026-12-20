import { expect, test } from '@playwright/test';
import WebSocket from 'ws';

import { desktopApp } from './desktop-draft-files-fixture';
import { openUpstreamSocket } from './real-ticket-server';
import { startScreenOpenProject, waitForStartScreen } from './start-screen';

// HS2-00JF6R: an open project's checkout-scoped tickets channel owns its stream lifecycle. The page
// opens against the real server, follows another writer's changes, and a dropped channel socket
// reconnects and re-reads the state a resync covers. Synthetic tickets only.

test('HS2-00JF6R runs an open project on its tickets channel alone, through a reconnect', async ({
  context,
  baseURL,
}) => {
  test.setTimeout(120_000);
  const app = await desktopApp(context, baseURL!);
  const { server } = app;
  try {
    const page = await app.launch();
    const prefix = `/__hotsheet/project-api/${server.checkoutId}`;
    const permissionReads: string[] = [];
    page.on('request', (request) => {
      const path = new URL(request.url()).pathname;
      if (path === `${prefix}/permissions` && request.method() === 'GET') permissionReads.push(path);
    });
    let welcomes = 0;
    let active: WebSocket | undefined;
    await page.routeWebSocket(
      (url) => url.pathname === `${prefix}/rt/tickets/ws`,
      (browser) => {
        // Bind the channel the way the web host's bridge does (docs/40 §40.15).
        const client = new URL(browser.url()).searchParams.get('client');
        const wire = new URL('/rt/tickets/ws', server.url);
        wire.protocol = 'ws:';
        wire.searchParams.set('secret', server.secret);
        wire.searchParams.set('checkout', server.checkoutId);
        wire.searchParams.set('scope', 'checkout');
        wire.searchParams.set('client', client ?? '');
        const upstream = openUpstreamSocket(browser, wire);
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
        upstream.on('message', (message: Buffer, binary) => {
          if (binary) return;
          const text = message.toString('utf8');
          if ((JSON.parse(text) as { type?: string }).type === 'welcome') welcomes++;
          browser.send(text);
        });
      },
    );
    await waitForStartScreen(page);
    await startScreenOpenProject(page).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
    await expect.poll(() => welcomes).toBe(1);
    // The channel's first scoped welcome is the project's initial resync.
    await expect.poll(() => permissionReads.length).toBeGreaterThan(0);

    const rows = page.locator('[data-action="select-ticket-row"]');
    const title = 'Synthetic ticket on the channel alone';
    const created = await server.request<{ id: string; slug: string }>('/tickets', 'POST', { title });
    await expect(rows.filter({ hasText: title })).toHaveCount(1);

    // A dropped socket is a failure; its reconnect resumes the cursor and resyncs the project.
    const reads = permissionReads.length;
    const renamed = 'Synthetic ticket renamed while the channel was down';
    active?.close();
    await server.request(`/tickets/${created.id}`, 'PATCH', { title: renamed });
    await expect.poll(() => welcomes, { timeout: 60_000 }).toBe(2);
    await expect(rows.filter({ hasText: renamed })).toHaveCount(1);
    await expect.poll(() => permissionReads.length).toBeGreaterThan(reads);
  } finally {
    await context.unrouteAll({ behavior: 'ignoreErrors' });
    await app.stop();
  }
});
