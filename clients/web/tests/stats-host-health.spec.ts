import { mkdir, writeFile } from 'node:fs/promises';
import { join } from 'node:path';

import { expect, type Page, test } from '@playwright/test';
import WebSocket from 'ws';

import { type HostHealthSnapshot, parseHostHealth, parseHostHealthSnapshot } from '../src/host-health';
import { HOST_HEALTH_SNAPSHOT_TOPIC, parseServerMessage } from '../src/realtime-protocol';
import { diskGrowthFixture, hostHealthFixture, LONG_WORKTREE_LABEL } from '../src/ux-demo/host-health-fixtures';
import { desktopApp } from './desktop-draft-files-fixture';
import { idleLegacyChangePoll } from './legacy-change-poll-idle';
import { openUpstreamSocket, proxyFetch } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';
import { startScreenOpenProject, waitForStartScreen } from './start-screen';

test('HS2-5K3XFW visible Stats uses host health snapshots without re-reading and releases interest when hidden', async ({
  context,
  baseURL,
}, testInfo) => {
  const disk = 'synthetic-stats-disk';
  const app = await desktopApp(context, baseURL!, {
    env: { HOTSHEET_HOST_HEALTH_SAMPLER: 'off' },
    seed: async ({ env }) => {
      const home = env.HOTSHEET_HOME!;
      await mkdir(home, { recursive: true });
      await writeFile(
        join(home, 'settings.json'),
        JSON.stringify({
          'host_health.disks': {
            [disk]: { monitor: false, label: 'Synthetic Stats Disk', mount: '/synthetic-stats-disk', manual: true },
          },
        }),
      );
    },
  });
  const { server } = app;
  let openedPage: Page | undefined;
  try {
    const page = await app.launch();
    openedPage = page;
    const prefix = `/__hotsheet/project-api/${server.checkoutId}`;
    const wire = new URL('/rt/host/ws', server.url);
    wire.protocol = 'ws:';
    wire.searchParams.set('secret', server.secret);
    wire.searchParams.set('checkout', server.checkoutId);
    let hostTopics = new Set<string>();
    let frames = 0;
    let reads = 0;
    let invalidations = 0;
    const redactHost = (snapshot: HostHealthSnapshot, name: string) => ({
      ...snapshot,
      host: { ...snapshot.host, name },
    });
    await page.route(`**${prefix}/host-health`, async (route) => {
      reads++;
      const response = await proxyFetch(route);
      if (!response.ok()) return route.fulfill({ response });
      const snapshot = parseHostHealth(await response.json());
      await route.fulfill({ response, json: redactHost(snapshot, 'Synthetic Stats baseline') });
    });
    // While the client still runs its legacy change stream, it idles: the host channel below carries
    // the invalidation (HS2-SEZK6F).
    await idleLegacyChangePoll(page);
    await page.routeWebSocket(
      (url) => url.pathname === `${prefix}/rt/host/ws`,
      (browser) => {
        const upstream = openUpstreamSocket(browser, wire);
        if (!upstream) return;
        const topics = new Set<string>();
        hostTopics = topics;
        const held: Array<string | Buffer> = [];
        browser.onMessage((message) => {
          const control = JSON.parse(message.toString()) as { type: string; topics?: string[] };
          if (control.type === 'hello' || control.type === 'subscribe') {
            for (const name of control.topics ?? []) topics.add(name);
          } else if (control.type === 'unsubscribe') {
            for (const name of control.topics ?? []) topics.delete(name);
          }
          if (upstream.readyState === WebSocket.OPEN) upstream.send(message);
          else held.push(message);
        });
        upstream.on('open', () => {
          for (const message of held.splice(0)) upstream.send(message);
        });
        upstream.on('message', (data: Buffer, binary) => {
          if (binary) return;
          const text = data.toString('utf8');
          const frame = parseServerMessage(text);
          // Observe the real invalidation, the host latest kind `host_health` naming the disks, and
          // forward it. If the browser still treated it as a request trigger, the read count below
          // would change after the second update.
          if (
            frame?.type === 'latest' &&
            frame.topic.startsWith('host_health:') &&
            (frame.data as { id?: unknown } | undefined)?.id === 'disks'
          )
            invalidations++;
          if (frame?.type !== 'latest' || frame.topic !== HOST_HEALTH_SNAPSHOT_TOPIC) {
            browser.send(text);
            return;
          }
          frames++;
          const snapshot = parseHostHealthSnapshot(frame.data);
          const decision = snapshot.disks.find(({ id }) => id === disk)?.decision;
          browser.send(JSON.stringify({ ...frame, data: redactHost(snapshot, `Synthetic Stats ${decision}`) }));
        });
      },
    );

    await waitForStartScreen(page);
    await startScreenOpenProject(page).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
    const stats = page.getByRole('button', { name: 'Cross-Project Stats' });
    const card = page.locator('[data-component="stats-this-mac"]');
    const update = (monitor: boolean) => server.request('/host-health/disks', 'PUT', { id: disk, monitor });
    const setVisibility = (state: 'visible' | 'hidden') =>
      page.evaluate((visibility) => {
        Object.defineProperty(document, 'visibilityState', { value: visibility, configurable: true });
        document.dispatchEvent(new Event('visibilitychange'));
      }, state);

    await expect.poll(() => hostTopics.has('permissions')).toBe(true);
    expect(hostTopics.has(HOST_HEALTH_SNAPSHOT_TOPIC)).toBe(false);
    await stats.click();
    await expect(card.getByRole('heading', { name: 'Synthetic Stats baseline' })).toBeVisible();
    await expect.poll(() => hostTopics.has(HOST_HEALTH_SNAPSHOT_TOPIC)).toBe(true);
    await update(true);
    await expect(card.getByRole('heading', { name: 'Synthetic Stats included' })).toBeVisible();
    await expect.poll(() => invalidations).toBeGreaterThanOrEqual(1);
    const readsWhileVisible = reads;
    const seen = invalidations;
    await update(false);
    await expect(card.getByRole('heading', { name: 'Synthetic Stats excluded' })).toBeVisible();
    await expect.poll(() => invalidations).toBeGreaterThan(seen);
    expect(reads).toBe(readsWhileVisible);

    await setVisibility('hidden');
    await expect.poll(() => hostTopics.has(HOST_HEALTH_SNAPSHOT_TOPIC)).toBe(false);
    expect(hostTopics.has('permissions')).toBe(true);
    const seenWhileHidden = frames;
    await update(true);
    expect(frames).toBe(seenWhileHidden);
    await setVisibility('visible');
    await expect.poll(() => hostTopics.has(HOST_HEALTH_SNAPSHOT_TOPIC)).toBe(true);
    await expect(card.getByRole('heading', { name: 'Synthetic Stats included' })).toBeVisible();

    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 900],
      ['phone', 390],
      ['wide-return', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme: width === 390 || label === 'wide-return' ? 'dark' : 'light' });
      await expect(card).toBeVisible();
      expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(
        1,
      );
      await waitForSettledMotion(page);
      await card.screenshot({ path: testInfo.outputPath(`stats-host-health-${label}.png`) });
    }
    await page.getByRole('tab', { name: /drafts/u }).click();
    await expect.poll(() => hostTopics.has(HOST_HEALTH_SNAPSHOT_TOPIC)).toBe(false);
  } finally {
    await openedPage?.unrouteAll({ behavior: 'ignoreErrors' });
    await openedPage?.close();
    await context.unrouteAll({ behavior: 'ignoreErrors' });
    await app.stop();
  }
});

test('HS2-KK02QB the store Disk card names the largest growing directory from the host snapshot', async ({
  context,
  baseURL,
}, testInfo) => {
  // Test processes never sample their own machine, so the real server's snapshot passes through the
  // real host channel and HTTP read with a synthetic growth record and Disk values in place.
  const disk = 'synthetic-growth-disk';
  const app = await desktopApp(context, baseURL!, {
    env: { HOTSHEET_HOST_HEALTH_SAMPLER: 'off' },
    seed: async ({ env }) => {
      const home = env.HOTSHEET_HOME!;
      await mkdir(home, { recursive: true });
      await writeFile(
        join(home, 'settings.json'),
        JSON.stringify({
          'host_health.disks': {
            [disk]: { monitor: false, label: 'Synthetic Growth Disk', mount: '/synthetic-growth-disk', manual: true },
          },
        }),
      );
    },
  });
  const { server } = app;
  let openedPage: Page | undefined;
  type Scenario = 'growth-none' | 'growth-measured' | 'growth-partial';
  let scenario: Scenario = 'growth-none';
  const withGrowth = (snapshot: HostHealthSnapshot) => ({
    ...snapshot,
    host: { ...snapshot.host, name: 'Synthetic Growth Host' },
    signals: {
      ...snapshot.signals,
      disk: { ...hostHealthFixture('normal').signals.disk, growth: diskGrowthFixture(scenario) },
    },
    disks: (snapshot.disks ?? []).filter((volume) => !volume.store),
  });
  try {
    const page = await app.launch();
    openedPage = page;
    const prefix = `/__hotsheet/project-api/${server.checkoutId}`;
    const wire = new URL('/rt/host/ws', server.url);
    wire.protocol = 'ws:';
    wire.searchParams.set('secret', server.secret);
    wire.searchParams.set('checkout', server.checkoutId);
    await page.route(`**${prefix}/host-health`, async (route) => {
      const response = await proxyFetch(route);
      if (!response.ok()) return route.fulfill({ response });
      await route.fulfill({ response, json: withGrowth(parseHostHealth(await response.json())) });
    });
    await page.routeWebSocket(
      (url) => url.pathname === `${prefix}/rt/host/ws`,
      (browser) => {
        const upstream = openUpstreamSocket(browser, wire);
        if (!upstream) return;
        const held: Array<string | Buffer> = [];
        browser.onMessage((message) => {
          if (upstream.readyState === WebSocket.OPEN) upstream.send(message);
          else held.push(message);
        });
        upstream.on('open', () => {
          for (const message of held.splice(0)) upstream.send(message);
        });
        upstream.on('message', (data: Buffer, binary) => {
          if (binary) return;
          const text = data.toString('utf8');
          const frame = parseServerMessage(text);
          if (frame?.type !== 'latest' || frame.topic !== HOST_HEALTH_SNAPSHOT_TOPIC) {
            browser.send(text);
            return;
          }
          browser.send(JSON.stringify({ ...frame, data: withGrowth(parseHostHealthSnapshot(frame.data)) }));
        });
      },
    );

    await waitForStartScreen(page);
    await startScreenOpenProject(page).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
    await page.getByRole('button', { name: 'Cross-Project Stats' }).click();
    const card = page.locator('[data-component="stats-this-mac"]');
    const diskCard = card.locator('[data-card-key="disk"]');
    // Each disk choice republishes the snapshot, which carries the next growth scenario.
    let monitor = false;
    const push = async (next: Scenario) => {
      scenario = next;
      monitor = !monitor;
      await server.request('/host-health/disks', 'PUT', { id: disk, monitor });
    };

    await expect(diskCard).toContainText('No growth measured yet');
    await push('growth-measured');
    await expect(diskCard.locator('[data-growth-line]')).toHaveText('Grew most: worktrees/hs2-x');
    await expect(diskCard).toContainText('+12 GB in 1h 00m');
    await push('growth-partial');
    const line = diskCard.locator('[data-growth-line]');
    await expect(line).toHaveAttribute('title', `Grew most: ${LONG_WORKTREE_LABEL}`);
    await expect(diskCard).toContainText('+3.4 GB in 1h 00m · partial walk');

    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 900],
      ['phone', 390],
      ['wide-return', 1440],
    ] as const) {
      for (const colorScheme of ['light', 'dark'] as const) {
        await page.setViewportSize({ width, height: 900 });
        await page.emulateMedia({ colorScheme });
        await expect(line).toBeVisible();
        // The long name stays on one line inside the card and keeps its last characters visible.
        const fit = await line.evaluate((node) => {
          const box = node.getBoundingClientRect();
          const cardBox = node.closest('[data-card-key="disk"]')!.getBoundingClientRect();
          return {
            inside: box.right <= cardBox.right + 0.5 && box.left >= cardBox.left - 0.5,
            oneLine: box.height < 2.2 * parseFloat(getComputedStyle(node).lineHeight || '16'),
            text: node.textContent,
          };
        });
        expect(fit.inside).toBe(true);
        expect(fit.oneLine).toBe(true);
        expect(fit.text).toBe(`Grew most: ${LONG_WORKTREE_LABEL}`);
        expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(
          1,
        );
        await waitForSettledMotion(page);
        await card.screenshot({ path: testInfo.outputPath(`kk02qb-growth-${label}-${colorScheme}.png`) });
      }
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await push('growth-measured');
    await expect(line).toHaveText('Grew most: worktrees/hs2-x');
    await card.screenshot({ path: testInfo.outputPath('kk02qb-growth-measured.png') });
    await push('growth-none');
    await expect(diskCard).toContainText('No growth measured yet');
    await card.screenshot({ path: testInfo.outputPath('kk02qb-growth-none.png') });
  } finally {
    await openedPage?.unrouteAll({ behavior: 'ignoreErrors' });
    await openedPage?.close();
    await context.unrouteAll({ behavior: 'ignoreErrors' });
    await app.stop();
  }
});
