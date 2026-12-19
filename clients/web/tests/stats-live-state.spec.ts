import { expect, type Page, test } from '@playwright/test';
import WebSocket from 'ws';

import type { FullTicket, LiveStateList, PollResponse } from '../src/api';
import { parseServerMessage } from '../src/realtime-protocol';
import { defined } from '../src/test-defined';
import { desktopApp } from './desktop-draft-files-fixture';
import { openUpstreamSocket, proxyFetch } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';
import { startScreenOpenProject, waitForStartScreen } from './start-screen';

test('HS2-5K3XFW visible Stats reads live agent state over the host channel and releases its interest when hidden', async ({
  context,
  baseURL,
}, testInfo) => {
  const app = await desktopApp(context, baseURL!);
  const { server } = app;
  let openedPage: Page | undefined;
  try {
    const page = await app.launch();
    openedPage = page;
    const snapshots = () => server.request<LiveStateList>('/live-state');
    const [initial] = (await snapshots()).stores;
    const topic = `live_state:${defined(initial).store}`;
    const prefix = `/__hotsheet/project-api/${server.checkoutId}`;
    const wire = new URL('/rt/host/ws', server.url);
    wire.protocol = 'ws:';
    wire.searchParams.set('secret', server.secret);
    wire.searchParams.set('checkout', server.checkoutId);
    let hostTopics = new Set<string>();
    // HS2-S012ZR: each open project also follows the host latest-value kinds on this same channel
    // (HS2-C47C43, `HOST_LATEST_TOPICS`), so its `live_state:*` wildcard keeps every store's frames
    // flowing whatever Stats wants. This case proves the Stats glance's own interest, so the proxy
    // records the wildcard the browser asks for but never forwards it, as it drops `/ws/poll` copies.
    const followerWildcard = 'live_state:*';
    let latestFrames = 0;
    let liveStateReads = 0;
    page.on('request', (request) => {
      if (new URL(request.url()).pathname === `${prefix}/live-state`) liveStateReads++;
    });
    // Keep the genuine project change cursor and all other events. Drop these snapshots from
    // just this transport so the visible update proves delivery from the real host channel.
    await page.route(`**${prefix}/ws/poll*`, async (route) => {
      const response = await proxyFetch(route, { headers: { ...route.request().headers(), connection: 'close' } });
      if (!response.ok()) return route.fulfill({ response });
      const payload = (await response.json()) as PollResponse;
      await route.fulfill({
        response,
        json: { ...payload, events: payload.events.filter(({ kind }) => kind !== 'live_state') },
      });
    });
    await page.routeWebSocket(
      (url) => url.pathname === `${prefix}/rt/host/ws`,
      (browser) => {
        const upstream = openUpstreamSocket(browser, wire);
        if (!upstream) return;
        const topics = new Set<string>();
        hostTopics = topics;
        const held: string[] = [];
        browser.onMessage((message) => {
          const control = JSON.parse(message.toString()) as { type: string; topics?: string[] };
          if (control.type === 'hello' || control.type === 'subscribe') {
            for (const name of control.topics ?? []) topics.add(name);
          } else if (control.type === 'unsubscribe') {
            for (const name of control.topics ?? []) topics.delete(name);
          }
          const kept = control.topics?.filter((name) => name !== followerWildcard);
          // A subscribe or unsubscribe that named only the wildcard has nothing left to send.
          if (kept?.length === 0 && control.type !== 'hello') return;
          const forwarded = JSON.stringify(kept ? { ...control, topics: kept } : control);
          if (upstream.readyState === WebSocket.OPEN) upstream.send(forwarded);
          else held.push(forwarded);
        });
        upstream.on('open', () => {
          for (const message of held.splice(0)) upstream.send(message);
        });
        upstream.on('message', (data: Buffer, binary) => {
          if (binary) return;
          const text = data.toString('utf8');
          const frame = parseServerMessage(text);
          if (frame?.type === 'latest' && frame.topic === topic) latestFrames++;
          browser.send(text);
        });
      },
    );

    await waitForStartScreen(page);
    await startScreenOpenProject(page).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
    const worker = 'synthetic-stats-worker';
    const claim = async (title: string) => {
      const ticket = await server.request<FullTicket>('/tickets', 'POST', { title });
      await server.request(`/tickets/${ticket.id}/claim`, 'POST', { worker, lease_minutes: 60 });
      return ticket;
    };
    const setVisibility = (state: 'visible' | 'hidden') =>
      page.evaluate((visibility) => {
        Object.defineProperty(document, 'visibilityState', { value: visibility, configurable: true });
        document.dispatchEvent(new Event('visibilitychange'));
      }, state);

    const stats = page.getByRole('button', { name: 'Cross-Project Stats' });
    await expect.poll(() => liveStateReads).toBeGreaterThan(0);
    await expect.poll(() => hostTopics.has('permissions')).toBe(true);
    expect(hostTopics.has(topic)).toBe(false);
    // HS2-S012ZR: the project's follower asks for every store's live state, which the proxy withholds.
    await expect.poll(() => hostTopics.has(followerWildcard)).toBe(true);
    await stats.click();
    const rightNow = page.locator('[data-component="stats-right-now"]');
    const row = rightNow.locator(`[data-store="${defined(initial).store}"]`);
    await expect(row).toBeVisible();
    await expect.poll(() => hostTopics.has(topic)).toBe(true);
    const readsWhileVisible = liveStateReads;
    const first = await claim('Synthetic Stats live work');
    await expect(row.locator(`[data-ticket="${first.slug}"]`)).toBeVisible();

    await setVisibility('hidden');
    await expect.poll(() => hostTopics.has(topic)).toBe(false);
    expect(hostTopics.has('permissions')).toBe(true);
    const framesBeforeHiddenChange = latestFrames;
    await server.request(`/tickets/${first.id}/release`, 'POST', { worker });
    const second = await claim('Synthetic Stats while hidden');
    await expect
      .poll(async () => defined((await snapshots()).stores[0]).claims.map((entry) => entry.slug))
      .toEqual([second.slug]);
    expect(latestFrames).toBe(framesBeforeHiddenChange);
    await setVisibility('visible');
    await expect.poll(() => hostTopics.has(topic)).toBe(true);
    await expect(row.locator(`[data-ticket="${second.slug}"]`)).toBeVisible();
    await expect(row.locator(`[data-ticket="${first.slug}"]`)).toHaveCount(0);
    expect(liveStateReads).toBe(readsWhileVisible);

    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 900],
      ['phone', 390],
      ['wide-return', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: width === 390 || label === 'wide-return' ? 'dark' : 'light' });
      await expect(rightNow).toBeVisible();
      expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(
        1,
      );
      await waitForSettledMotion(page);
      await rightNow.screenshot({ path: testInfo.outputPath(`stats-live-${label}.png`) });
    }
    await page.getByRole('tab', { name: /drafts/u }).click();
    await expect.poll(() => hostTopics.has(topic)).toBe(false);
  } finally {
    await openedPage?.unrouteAll({ behavior: 'ignoreErrors' });
    await openedPage?.close();
    await context.unrouteAll({ behavior: 'ignoreErrors' });
    await app.stop();
  }
});
