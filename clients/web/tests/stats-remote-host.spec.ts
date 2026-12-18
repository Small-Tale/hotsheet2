import { mkdir } from 'node:fs/promises';

import { expect, type Page, test } from '@playwright/test';
import WebSocket from 'ws';

import type { HostHealthSnapshot } from '../src/host-health';
import { HOST_HEALTH_SNAPSHOT_TOPIC, parseServerMessage } from '../src/realtime-protocol';
import { hostHealthFixture } from '../src/ux-demo/host-health-fixtures';
import { openUpstreamSocket, proxyFetch, realTicketServer } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

/**
 * HS2-0TRWE1: project Stats for a remote tab shows that tab's own server's host health. One real
 * isolated server plays this computer (a local tab) and a paired remote (a remote tab restored from
 * the desktop's remote list, its checkout-scoped paths rewritten to the native checkout as the bridge
 * does). Each path's host-health reads and host-channel snapshots are replaced by synthetic hosts, so
 * the two machines differ and no real host, process or disk name reaches a capture.
 */
type Server = Awaited<ReturnType<typeof realTicketServer>>;
const BINDING = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
const CAPTURES = 'target/visual-captures';

function named(scenario: Parameters<typeof hostHealthFixture>[0], name: string): HostHealthSnapshot {
  const snapshot = hostHealthFixture(scenario);
  return { ...snapshot, host: { ...snapshot.host, name } };
}

/** Forward one tab path's host channel, replacing its host-health snapshots with `snapshot()`. */
async function syntheticHostChannel(page: Page, apiPath: string, server: Server, snapshot: () => unknown) {
  const target = new URL('/rt/host/ws', server.url);
  target.protocol = 'ws:';
  target.searchParams.set('secret', server.secret);
  await page.routeWebSocket(
    (url) => url.pathname === `${apiPath}/rt/host/ws`,
    (socket) => {
      const peer = openUpstreamSocket(socket, target);
      if (!peer) return;
      socket.onMessage((message) => {
        if (peer.readyState === WebSocket.OPEN) peer.send(message);
        else if (peer.readyState === WebSocket.CONNECTING)
          peer.once('open', () => {
            peer.send(message);
          });
      });
      peer.on('message', (message, isBinary) => {
        if (isBinary || !Buffer.isBuffer(message)) return;
        const text = message.toString('utf8');
        const frame = parseServerMessage(text);
        if (frame?.type !== 'latest' || frame.topic !== HOST_HEALTH_SNAPSHOT_TOPIC) {
          socket.send(text);
          return;
        }
        const data = snapshot();
        if (data !== undefined) socket.send(JSON.stringify({ ...frame, data }));
      });
    },
  );
}

async function openLocalAndRemote(page: Page, server: Server) {
  const localId = server.checkoutId;
  const apiPath = `/__hotsheet/project-api/${localId}`;
  const remoteId = `remote:${BINDING}:${server.checkoutId}`;
  const remotePath = `/__hotsheet/project-api/${encodeURIComponent(remoteId)}`;
  // Change streams fall back to their long poll through each tab's path.
  await page.routeWebSocket(/.*/u, (route) => {
    void route.close();
  });
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/u, (route) =>
    route.fulfill({
      status: 201,
      json: { id: localId, root: server.root, name: 'Launch', stores: [server.store], apiPath },
    }),
  );
  await page.route(/\/__hotsheet\/remotes(?:\/.*)?$/u, (route) => {
    const path = new URL(route.request().url()).pathname.replace('/__hotsheet/remotes', '');
    if (path === '')
      return route.fulfill({
        json: [
          {
            id: BINDING,
            label: 'Pairing 5FAV',
            origin: 'https://build.example.test:7400',
            identity: { server_id: 'server-5FAV', ca_fingerprint: null },
            revision: 1,
            revoked: false,
            last_failure: null,
            stale: false,
            last_confirmed_checkouts: [{ id: server.checkoutId, name: 'API' }],
          },
        ],
      });
    if (path === '/selected-projects')
      return route.fulfill({ json: [{ binding_id: BINDING, checkout_id: server.checkoutId }] });
    if (path === `/${BINDING}/projects/${server.checkoutId}/open`)
      return route.fulfill({
        json: {
          id: remoteId,
          root: remoteId,
          name: 'Build Host · API',
          remoteHost: 'Build Host',
          stores: [],
          apiPath: remotePath,
        },
      });
    if (path.endsWith('/session')) return route.fulfill({ json: { binding_id: path.split('/')[1] } });
    return route.fulfill({ status: 404, json: { error: 'Not in this fixture.' } });
  });
  for (const [prefix, encoded] of [
    [apiPath, undefined],
    [remotePath, encodeURIComponent(remoteId)],
  ] as const)
    await page.route(`**${prefix}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      let path = incoming.pathname.slice(prefix.length);
      if (encoded) path = path.replace(`/checkouts/${encoded}`, `/checkouts/${server.checkoutId}`);
      try {
        const response = await proxyFetch(route, {
          url: `${server.url}${path}${incoming.search}`,
          headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
          timeout: 60_000,
        });
        await route.fulfill({ response });
      } catch {
        await route.abort().catch(() => undefined);
      }
    });
  await page.addInitScript((root) => {
    localStorage.setItem('hotsheet.open-projects', JSON.stringify([root]));
  }, server.root);
  return { apiPath, remotePath };
}

async function captureWidths(page: Page, name: string) {
  for (const [label, width, height] of [
    ['wide', 1440, 900],
    ['medium', 1024, 900],
    ['narrow', 390, 844],
    ['wide-return', 1440, 900],
  ] as const) {
    await page.setViewportSize({ width, height });
    const section = page.locator('[data-component="stats-this-mac"]');
    await expect(section).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    // Start the capture at the section's header, a little below the pane's top edge.
    await section.evaluate((element) => {
      element.scrollIntoView({ block: 'start' });
      element.closest('[class*="pane__content"]')?.scrollBy(0, -24);
    });
    await waitForSettledMotion(page);
    const browser = page.context().browser()?.browserType().name() ?? 'browser';
    await page.screenshot({ path: `${CAPTURES}/${name}-${browser}-${label}.png` });
  }
}

test('HS2-0TRWE1 project Stats shows a remote tab its own server, loading until it reports, then this machine again', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await mkdir(CAPTURES, { recursive: true });
  const server = await realTicketServer({ env: { HOTSHEET_HOST_HEALTH_SAMPLER: 'off' } });
  try {
    const paths = await openLocalAndRemote(page, server);
    const local = named('normal', 'launch-host');
    const remote = named('disks', 'build-host');
    let remoteReported = false;
    let releaseRemote: () => void = () => undefined;
    const remoteRelease = new Promise<void>((resolve) => {
      releaseRemote = resolve;
    });
    await syntheticHostChannel(page, paths.apiPath, server, () => local);
    await syntheticHostChannel(page, paths.remotePath, server, () => (remoteReported ? remote : undefined));
    await page.route(
      (url) => url.pathname === `${paths.apiPath}/host-health`,
      (route) => route.fulfill({ json: local }),
    );
    // The remote has not reported until released: its read waits and its channel drops snapshots.
    await page.route(
      (url) => url.pathname === `${paths.remotePath}/host-health`,
      async (route) => {
        await remoteRelease;
        await route.fulfill({ json: remote }).catch(() => undefined);
      },
    );
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    const remoteTab = page.locator('[data-tab-kind="project"][data-location="remote"]');
    const localTab = page.locator('[data-tab-kind="project"][data-location="local"]').first();
    await expect(remoteTab).toHaveCount(1);

    // Local project Stats: this machine, with its own disk choices.
    await localTab.click();
    await page.locator('[data-component="project-summary"]').first().click();
    await expect(page.getByRole('region', { name: 'Launch Project Statistics' })).toBeVisible();
    const section = page.locator('[data-component="stats-this-mac"]');
    await expect(section.getByRole('heading', { name: 'launch-host' })).toBeVisible();
    await expect(section.locator('[data-host-context]')).toContainText('Server host ·');

    // Remote project Stats keeps Stats open, and waits on the remote rather than showing this machine.
    await remoteTab.click();
    await expect(page.getByRole('region', { name: 'Build Host · API Project Statistics' })).toBeVisible();
    await expect(section).toHaveAttribute('data-state', 'empty');
    await expect(section).toContainText('Loading Build Host Health');
    await expect(section).not.toContainText('launch-host');
    await expect(section.locator('[data-card]')).toHaveCount(0);
    await captureWidths(page, 'hs2-0trwe1-remote-loading');

    remoteReported = true;
    releaseRemote();
    await expect(section.getByRole('heading', { name: 'build-host' })).toBeVisible();
    await expect(section.locator('[data-host-context]')).toContainText('Paired Remote ·');
    await expect(section.locator('[data-card="disk"]').first()).toBeVisible();
    // A remote's new disk is named, and the choice is left to that machine.
    await expect(section.locator('[data-pending-disk]')).toContainText('in Hot Sheet on build-host.');
    await expect(section.locator('[data-action="choose-host-disk"]')).toHaveCount(0);
    await captureWidths(page, 'hs2-0trwe1-remote-light');
    await page.emulateMedia({ colorScheme: 'dark' });
    await captureWidths(page, 'hs2-0trwe1-remote-dark');
    await page.emulateMedia({ colorScheme: 'light' });

    // Back to the local project: this machine again.
    await localTab.click();
    await expect(page.getByRole('region', { name: 'Launch Project Statistics' })).toBeVisible();
    await expect(section.getByRole('heading', { name: 'launch-host' })).toBeVisible();
    await expect(section.locator('[data-host-context]')).toContainText('Server host ·');
    await expect(section).not.toContainText('build-host');
    // And to the remote once more: its snapshot is kept, with no loading flash.
    await remoteTab.click();
    await expect(section.getByRole('heading', { name: 'build-host' })).toBeVisible();
  } finally {
    await server.stop(page);
  }
});
