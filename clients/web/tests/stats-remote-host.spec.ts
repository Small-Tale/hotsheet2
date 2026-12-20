import { mkdir } from 'node:fs/promises';

import { expect, type Page, test } from '@playwright/test';
import WebSocket from 'ws';

import type { HostHealthSnapshot } from '../src/host-health';
import { projectScopedServerPath } from '../src/project-bridge';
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

/** One remote project tab of the fixture: a binding (one remote server) and a checkout on it. */
interface RemoteTab {
  binding: string;
  checkout: string;
  name: string;
  remoteHost: string;
}

const BUILD_API: RemoteTab = { binding: BINDING, checkout: 'api', name: 'API', remoteHost: 'Build Host' };

function remotePaths(tab: RemoteTab, server: Server) {
  // The first tab uses the server's own checkout; others name synthetic checkouts the bridge maps to it.
  const checkout = tab.checkout === 'api' ? server.checkoutId : tab.checkout;
  const id = `remote:${tab.binding}:${checkout}`;
  return { checkout, id, apiPath: `/__hotsheet/project-api/${encodeURIComponent(id)}` };
}

async function openLocalAndRemote(page: Page, server: Server, tabs: readonly RemoteTab[] = [BUILD_API]) {
  const localId = server.checkoutId;
  const apiPath = `/__hotsheet/project-api/${localId}`;
  const remotes = tabs.map((tab) => ({ tab, ...remotePaths(tab, server) }));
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
        json: [...new Set(tabs.map((tab) => tab.binding))].map((binding) => ({
          id: binding,
          label: `Pairing ${binding.slice(-4)}`,
          origin: `https://${binding.slice(-4).toLowerCase()}.example.test:7400`,
          identity: { server_id: `server-${binding.slice(-4)}`, ca_fingerprint: null },
          revision: 1,
          revoked: false,
          last_failure: null,
          stale: false,
          last_confirmed_checkouts: remotes
            .filter((remote) => remote.tab.binding === binding)
            .map((remote) => ({ id: remote.checkout, name: remote.tab.name })),
        })),
      });
    if (path === '/selected-projects')
      return route.fulfill({
        json: remotes.map((remote) => ({ binding_id: remote.tab.binding, checkout_id: remote.checkout })),
      });
    const opened = remotes.find((remote) => path === `/${remote.tab.binding}/projects/${remote.checkout}/open`);
    if (opened)
      return route.fulfill({
        json: {
          id: opened.id,
          root: opened.id,
          name: `${opened.tab.remoteHost} · ${opened.tab.name}`,
          remoteHost: opened.tab.remoteHost,
          stores: [],
          apiPath: opened.apiPath,
        },
      });
    if (path.endsWith('/session')) return route.fulfill({ json: { binding_id: path.split('/')[1] } });
    return route.fulfill({ status: 404, json: { error: 'Not in this fixture.' } });
  });
  for (const [prefix, encoded] of [
    [apiPath, undefined],
    ...remotes.map((remote) => [remote.apiPath, encodeURIComponent(remote.id)] as const),
  ] as const)
    await page.route(`**${prefix}/**`, async (route) => {
      const incoming = new URL(route.request().url());
      let path = incoming.pathname.slice(prefix.length);
      if (encoded) path = path.replace(`/checkouts/${encoded}`, `/checkouts/${server.checkoutId}`);
      try {
        const response = await proxyFetch(route, {
          // A channel poll is scoped to the checkout as the project bridge sends it (HS2-SEZK6F).
          url: `${server.url}${path.startsWith('/rt/') ? projectScopedServerPath(server.checkoutId, `${path}${incoming.search}`) : `${path}${incoming.search}`}`,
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
  return { apiPath, remotePath: remotes[0]?.apiPath ?? '', remotes };
}

/**
 * Open Cross-Project Stats from the Global Dashboards menu. With four project tabs at 1440 px the tab
 * strip folds its dashboard buttons into that menu; waiting for the menu button and settled motion
 * first keeps the click from racing the strip's fit pass.
 */
async function openCrossProjectStats(page: Page) {
  const menu = page.getByRole('button', { name: 'Global Dashboards' });
  await expect(menu).toBeVisible();
  await waitForSettledMotion(page);
  await menu.click();
  await page.getByRole('menuitemcheckbox', { name: 'Cross-Project Stats' }).click();
  await expect(page.getByRole('region', { name: 'Cross-Project Stats' })).toBeVisible();
}

async function captureWidths(page: Page, name: string) {
  for (const [label, width, height] of [
    ['wide', 1440, 900],
    ['medium', 1024, 900],
    ['narrow', 390, 844],
    ['wide-return', 1440, 900],
  ] as const) {
    await page.setViewportSize({ width, height });
    const section = page.locator('[data-component="stats-this-mac"]').first();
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

test('HS2-2396Q3 cross-project Stats shows this machine, then one section per remote server with an open tab', async ({
  page,
}) => {
  test.setTimeout(150_000);
  await mkdir(CAPTURES, { recursive: true });
  const server = await realTicketServer({ env: { HOTSHEET_HOST_HEALTH_SAMPLER: 'off' } });
  const LAB = '01ARZ3NDEKTSV4RRFFQ69G5FB0';
  // Build Host has two open tabs; Analysis Lab one, and it sorts first by name.
  const tabs: RemoteTab[] = [
    BUILD_API,
    { binding: BINDING, checkout: 'web-e5f6', name: 'Web', remoteHost: 'Build Host' },
    { binding: LAB, checkout: 'ops-a1a1', name: 'Ops', remoteHost: 'Analysis Lab' },
  ];
  try {
    const paths = await openLocalAndRemote(page, server, tabs);
    const local = named('normal', 'launch-host');
    const snapshots = new Map<string, HostHealthSnapshot>([
      [BINDING, named('disks', 'build-host')],
      [LAB, named('crossed', 'analysis-lab')],
    ]);
    const healthReads = new Map<string, number>();
    await syntheticHostChannel(page, paths.apiPath, server, () => local);
    await page.route(
      (url) => url.pathname === `${paths.apiPath}/host-health`,
      (route) => route.fulfill({ json: local }),
    );
    for (const remote of paths.remotes) {
      const snapshot = () => snapshots.get(remote.tab.binding);
      await syntheticHostChannel(page, remote.apiPath, server, snapshot);
      await page.route(
        (url) => url.pathname === `${remote.apiPath}/host-health`,
        (route) => {
          healthReads.set(remote.id, (healthReads.get(remote.id) ?? 0) + 1);
          return route.fulfill({ json: snapshot() });
        },
      );
    }
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await expect(page.locator('[data-tab-kind="project"][data-location="remote"]')).toHaveCount(3);
    await openCrossProjectStats(page);
    const sections = page.locator('[data-component="stats-this-mac"]');
    const headings = sections.getByRole('heading', { level: 3 });
    // This machine first, then servers by name; two Build Host tabs are one section.
    await expect(headings).toHaveText(['launch-host', 'analysis-lab', 'build-host']);
    await expect(sections.nth(0).locator('[data-host-context]')).toContainText('Server host ·');
    await expect(sections.nth(1).locator('[data-host-context]')).toContainText('Paired Remote ·');
    await expect(sections.nth(1).locator('[data-card="disk"]')).toHaveAttribute('data-status', 'warning');
    await expect(sections.nth(2).locator('[data-pending-disk]')).toContainText('in Hot Sheet on build-host.');
    await expect(sections.locator('[data-action="choose-host-disk"]')).toHaveCount(0);
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await captureWidths(page, `hs2-2396q3-all-${scheme}`);
      await sections.nth(2).evaluate((element) => {
        element.scrollIntoView({ block: 'start' });
      });
      await waitForSettledMotion(page);
      const browser = page.context().browser()?.browserType().name() ?? 'browser';
      await page.screenshot({ path: `${CAPTURES}/hs2-2396q3-all-${scheme}-${browser}-third-section.png` });
    }
    await page.emulateMedia({ colorScheme: 'light' });

    // Closing Analysis Lab's only tab removes its section; Build Host keeps one section.
    const labName = 'Analysis Lab · Ops';
    await page.getByRole('tab', { name: labName }).click();
    await page.getByRole('button', { name: `Close ${labName}` }).click();
    await page.getByRole('button', { name: 'Close Project' }).click();
    await expect(page.locator('[data-tab-kind="project"][data-location="remote"]')).toHaveCount(2);
    await openCrossProjectStats(page);
    await expect(headings).toHaveText(['launch-host', 'build-host']);
  } finally {
    await server.stop(page);
  }
});
