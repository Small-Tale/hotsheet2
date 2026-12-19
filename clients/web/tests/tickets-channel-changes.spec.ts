import { expect, type Locator, type Page, test, type TestInfo } from '@playwright/test';
import WebSocket from 'ws';

import { desktopApp } from './desktop-draft-files-fixture';
import { openUpstreamSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';
import { startScreenOpenProject, waitForStartScreen } from './start-screen';

// HS2-44YMZ1: an open project's ticket changes arrive on its checkout-scoped tickets channel. The
// legacy change stream answers its handshake and then holds every later read, so only the real
// server's tickets channel can deliver another writer's changes. Synthetic tickets only.

async function captureWidths(page: Page, row: Locator, name: string, testInfo: TestInfo) {
  for (const [width, state] of [
    [1440, 'wide'],
    [900, 'medium'],
    [390, 'phone'],
    [1440, 'wide-return'],
  ] as const) {
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ colorScheme: width === 390 || state === 'wide-return' ? 'dark' : 'light' });
    await expect(row).toBeVisible();
    await waitForSettledMotion(page);
    await page.screenshot({ path: testInfo.outputPath(`tickets-channel-${name}-${state}.png`) });
  }
}

test('HS2-44YMZ1 applies another writer’s ticket changes from the checkout-scoped tickets channel', async ({
  context,
  baseURL,
}, testInfo) => {
  test.setTimeout(120_000);
  const app = await desktopApp(context, baseURL!);
  const { server } = app;
  try {
    const page = await app.launch();
    const prefix = `/__hotsheet/project-api/${server.checkoutId}`;
    let welcomes = 0;
    let scoped: string | undefined;
    let active: WebSocket | undefined;
    const clients: (string | null)[] = [];
    const delivered: { kind: string; slug: string; cursor: number; epoch: string }[] = [];
    await page.route(`**${prefix}/ws/poll*`, async (route) => {
      if (!new URL(route.request().url()).searchParams.has('since'))
        await route.fulfill({ json: { cursor: 0, events: [], overflow: false } });
    });
    await page.routeWebSocket(
      (url) => url.pathname === `${prefix}/rt/tickets/ws`,
      (browser) => {
        // The bridge binds the tab's tickets channel to the project's own checkout (docs/40 §40.15).
        const client = new URL(browser.url()).searchParams.get('client');
        clients.push(client);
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
          const frame = JSON.parse(message.toString('utf8')) as {
            type: string;
            checkout_scope?: string;
            data?: (typeof delivered)[number];
          };
          if (frame.type === 'welcome') {
            welcomes++;
            scoped = frame.checkout_scope;
          }
          if (frame.type === 'event' && frame.data) delivered.push(frame.data);
          browser.send(message.toString('utf8'));
        });
      },
    );
    await waitForStartScreen(page);
    await startScreenOpenProject(page).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
    await expect.poll(() => welcomes).toBe(1);
    expect(scoped).toBe(server.checkoutId);
    expect(clients[0]).toMatch(/^[A-Za-z0-9._-]{1,128}$/u);

    const rows = page.locator('[data-action="select-ticket-row"]');
    const title = 'Synthetic ticket from another writer';
    const created = await server.request<{ id: string; slug: string }>('/tickets', 'POST', { title });
    await expect
      .poll(() => delivered.some((event) => event.kind === 'created' && event.slug === created.slug))
      .toBe(true);
    const createdEvent = delivered.find((event) => event.kind === 'created' && event.slug === created.slug)!;
    expect(createdEvent.epoch).toEqual(expect.any(String));
    expect(createdEvent.cursor).toBeGreaterThan(0);
    const row = rows.filter({ hasText: title });
    await expect(row).toHaveCount(1);
    await captureWidths(page, row, 'created', testInfo);

    // A dropped socket resumes from its cursor: a change made while it was down still arrives.
    const renamed = 'Synthetic ticket renamed while the channel was down';
    const reconnected = welcomes;
    active?.close();
    await server.request(`/tickets/${created.id}`, 'PATCH', { title: renamed });
    await expect.poll(() => welcomes, { timeout: 60_000 }).toBeGreaterThan(reconnected);
    await expect(rows.filter({ hasText: renamed })).toHaveCount(1);
    await expect(rows.filter({ hasText: title })).toHaveCount(0);
  } finally {
    await context.unrouteAll({ behavior: 'ignoreErrors' });
    await app.stop();
  }
});
