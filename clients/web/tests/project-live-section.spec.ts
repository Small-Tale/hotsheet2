import { spawnSync } from 'node:child_process';

import { expect, type Locator, type Page, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { HOST_CPU_TOPIC, HOST_HARDWARE_TOPIC } from '../src/host-channel-feed';
import type { HostCpuFrame } from '../src/host-cpu-feed';
import type { HostHardwareFrame } from '../src/host-hardware-feed';
import { isRecord, tryParseJson } from '../src/json-value';
import { isMobileViewport } from '../src/mobile-layout';
import { projectScopedServerPath } from '../src/project-bridge';
import { HOST_HEALTH_SNAPSHOT_TOPIC } from '../src/realtime-protocol';
import { remoteProjectId } from '../src/remote-projects/identity';
import { defined } from '../src/test-defined';
import { demoHardwareFrame, hostGaugeDemoReadings } from '../src/ux-demo/host-gauge-fixtures';
import { hostHealthFixture } from '../src/ux-demo/host-health-fixtures';
import { demoHostHealth, demoLiveCiRuns, demoLiveState } from '../src/ux-demo/live-section-fixtures';
import { fakeGithubActions } from './fake-github-actions';
import { mockHostChannel } from './host-channel-fixture';
import { openMockedProject, projectTab } from './open-mocked-project';
import { expectProjectSidebarLayout, showProjectSidebarAt } from './project-sidebar-layout';
import { openUpstreamSocket, proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { waitForSettledMotion } from './settled-motion';

type Server = Awaited<ReturnType<typeof realTicketServer>>;
const hostSocketPath = (id: string) => `/__hotsheet/project-api/${encodeURIComponent(id)}/rt/host/ws`;
/** The real server's host channel for the checkout, as the bridge reaches it (HS2-XJ0KD6). */
function serverHostChannel(server: { url: string; secret: string; checkoutId: string }): URL {
  const target = new URL('/rt/host/ws', server.url);
  target.protocol = target.protocol === 'https:' ? 'wss:' : 'ws:';
  target.searchParams.set('secret', server.secret);
  target.searchParams.set('checkout', server.checkoutId);
  return target;
}

/** Live CI fixtures use the real monitor with a loopback provider and a synthetic token. */
async function watchedCiFixture() {
  const provider = await fakeGithubActions();
  try {
    const server = await realTicketServer({ env: { ...provider.env(), HOTSHEET_JOB_MONITOR_AUTOSTART: 'on' } });
    const repository = 'acme/widgets';
    const sha = '9f8e7d6c5b4a'.padEnd(40, '0');
    return {
      server,
      async report(
        id: number,
        workflow: string,
        status: 'queued' | 'in_progress' | 'failure',
        startedAtMs: number,
        finishedAtMs?: number,
      ) {
        if (status !== 'failure') provider.run(repository, { id, sha, workflow, status });
        await server.request(`/checkouts/${server.checkoutId}/ci-status`, 'POST', {
          status,
          branch: 'main',
          sha,
          workflow,
          run_url: `https://github.com/${repository}/actions/runs/${String(id)}`,
          started_at_ms: startedAtMs,
          ...(finishedAtMs === undefined ? {} : { finished_at_ms: finishedAtMs }),
        });
      },
      async stop(page: Page) {
        try {
          await server.stop(page);
        } finally {
          await provider.close();
        }
      },
    };
  } catch (error) {
    await provider.close();
    throw error;
  }
}

/** Show the project sidebar's Host Stats page; its host header carries the host's callouts (HS2-NJE8DW). */
async function openHostStats(sidebar: Locator): Promise<Locator> {
  const pager = sidebar.locator('#project-sidebar-pages');
  await pager.getByRole('tab', { name: 'Page 2 of 2: Host Stats' }).click();
  await expect(pager).toHaveAttribute('data-page', 'host-stats');
  return pager.locator('[data-host-stats-page]');
}

/** Open the real app on an isolated server through the dev proxy, as archive-load-more does. */
async function openProject(
  page: Page,
  server: Server,
  beforeLoad?: () => Promise<unknown>,
  /** The browser's id for the project: a `remote:` id opens it as a cross-server tab (HS2-4R99XY). */
  projectId = server.checkoutId,
  /** Sees each proxied response body before the page receives it, so it orders ahead of what the page does next. */
  observe?: (path: string, body: Buffer) => void,
) {
  const apiPath = `/__hotsheet/project-api/${encodeURIComponent(projectId)}`;
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: projectId, root: server.root, name: 'live', stores: [server.store], apiPath },
    }),
  );
  await page.route(`**${apiPath}/**`, async (route) => {
    const incoming = new URL(route.request().url()),
      path = incoming.pathname.slice(apiPath.length);
    try {
      const response = await proxyFetch(route, {
        // A channel poll is scoped to the checkout as the project bridge sends it (HS2-SEZK6F).
        url: `${server.url}${path.startsWith('/rt/') ? projectScopedServerPath(server.checkoutId, `${path}${incoming.search}`) : `${path}${incoming.search}`}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
        timeout: 60_000,
      });
      if (observe) observe(path, await response.body());
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  // Routes registered here win over the project proxy above (Playwright tries the newest first).
  await beforeLoad?.();
  await page.goto('/');
  await openMockedProject(page);
}

test('HS2-Z9DAYD keeps a full battery quiet and shows a below-50% warning on Host Stats', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    const highCharge = demoHostHealth('normal');
    highCharge.sampled_at = new Date().toISOString();
    highCharge.signals.power.on_battery = true;
    highCharge.signals.memory.available_bytes = 8 * 1024 ** 3;
    highCharge.signals.memory.total_bytes = 16 * 1024 ** 3;
    let lowCharge = false;
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server, () =>
      page.route('**/host-health', (route) =>
        route.fulfill({
          json: lowCharge ? { ...demoHostHealth('battery'), sampled_at: highCharge.sampled_at } : highCharge,
        }),
      ),
    );
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    const resources = sidebar.locator('[data-host-resource-summary="compact"]');
    await expect(resources.getByRole('region', { name: 'RAM: 50%' })).toBeVisible({ timeout: 30_000 });
    // The Project page's Live line is passive and never carries host callouts (HS2-NJE8DW).
    await expect(live.locator('[data-host-callout]')).toHaveCount(0);
    const hostStats = await openHostStats(sidebar);
    const header = hostStats.locator('[data-host-header="local"]');
    await expect(header).toContainText('This computer · updated just now');
    await expect(header.locator('[data-host-callout="power"]')).toHaveCount(0);
    await sidebar.screenshot({ path: 'target/visual-captures/hs2-z9dayd-battery-100-sidebar-1280.png' });
    lowCharge = true;
    await page.reload();
    // The chosen page survives the reload; the callout sits in the host header, above Resources.
    const callout = header.locator('[data-host-callout="power"]');
    await expect(callout).toContainText('On battery · 49%', { timeout: 30_000 });
    await expect(live.locator('[data-host-callout]')).toHaveCount(0);
    const [calloutBox, resourcesBox] = await Promise.all([
      callout.boundingBox(),
      hostStats.getByRole('heading', { name: 'Resources' }).boundingBox(),
    ]);
    expect(calloutBox!.y + calloutBox!.height).toBeLessThan(resourcesBox!.y);
    for (const width of [1280, 760, 390, 1280]) {
      await showProjectSidebarAt(page, width);
      await expect(callout).toBeVisible();
      await callout.scrollIntoViewIfNeeded();
      await sidebar.screenshot({ path: `target/visual-captures/hs2-z9dayd-battery-49-${width}.png` });
      if (width === 390) await page.screenshot({ path: 'target/visual-captures/hs2-z9dayd-battery-49-page-390.png' });
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await sidebar.screenshot({ path: 'target/visual-captures/hs2-z9dayd-battery-49-dark-1280.png' });
  } finally {
    await server.stop(page);
  }
});

// HS2-F788GW: the project sidebar's Live section, from the server's real `/live-state` and the change
// stream, compact by default; the header action switches to the detail rows and the choice survives a
// reload, and the section sits under the completion chart.
test('project sidebar shows resource and persistent Host Stats pages (HS2-NJE8DW)', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const ready = await server.request<{ id: string }>('/tickets', 'POST', { title: 'Ready work', category: 'task' });
    await server.request(`/tickets/${ready.id}`, 'PATCH', { up_next: true });
    // Change delivery falls back from the (unproxied) WebSocket to the forwarded long poll.
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server);

    const sidebar = page.locator('section[aria-label="Project sidebar"]').first(),
      pager = sidebar.locator('#project-sidebar-pages'),
      live = sidebar.locator('[data-component="project-live-section"]'),
      resources = sidebar.locator('[data-host-resource-summary="compact"]');
    const selectedPageOffset = () =>
      pager.locator('.kui-paged-view__viewport').evaluate((viewport) => {
        const view = viewport.parentElement as HTMLElement;
        const selected = viewport.querySelector<HTMLElement>(`[data-paged-view-page="${view.dataset.page}"]`)!;
        return Math.abs(selected.getBoundingClientRect().left - viewport.getBoundingClientRect().left);
      });
    await expect(resources).toBeVisible({ timeout: 30_000 });
    await expect(resources).toContainText('CPU');
    await expect(resources).toContainText('GPU');
    await expect(resources).toContainText('RAM');
    await expect(resources).toContainText('AI');
    await expect(resources).toContainText('tok/min');
    await expect(live.locator('svg.glance-gauge')).toHaveCount(0);
    // With nothing to show, the passive Live line is hidden and takes no slot (HS2-NJE8DW).
    await expect(live).toBeHidden();
    const order = await sidebar.evaluate((root) =>
      ['project-summary', 'host-resource-summary', 'repository-summary'].map((name) => {
        const node = root.querySelector(`[data-component="${name}"], [data-${name}]`);
        return node ? node.getBoundingClientRect().top : -1;
      }),
    );
    expect(order[0]).toBeGreaterThanOrEqual(0);
    expect(order[1]).toBeGreaterThan(defined(order[0]));
    expect(order[2]).toBeGreaterThan(defined(order[1]));

    const tabs = pager.getByRole('tablist', { name: 'Project sidebar pages' });
    await expect(tabs.getByRole('tab')).toHaveCount(2);
    await tabs.getByRole('tab', { name: 'Page 2 of 2: Host Stats' }).click();
    await expect
      .poll(() =>
        page.evaluate((key) => localStorage.getItem(key), `hotsheet.project.${server.checkoutId}.sidebar-page`),
      )
      .toBe('host-stats');
    await expect(pager).toHaveAttribute('data-page', 'host-stats');
    await expect.poll(selectedPageOffset).toBeLessThanOrEqual(1);
    const hostStats = pager.locator('[data-host-stats-page]');
    await expect(hostStats).toBeVisible();
    // The host header names this machine above Resources (HS2-NJE8DW). Test servers run with
    // HOTSHEET_HOST_HEALTH_SAMPLER=off, so no sample ever arrives and the header says so (HS2-34KY0D).
    const header = hostStats.locator('[data-host-header="local"]');
    const expectHeaderAlignment = async () => {
      await expectProjectSidebarLayout(page, true);
      await expect(header.getByRole('heading', { level: 2 })).toBeVisible();
      await expect(header.getByText('This computer · no report yet', { exact: true })).toBeVisible();
      // HS2-BG8M3G: the first ListHeader now belongs to Resources. Measure the two local text lines.
      const alignment = await header.evaluate((root) => {
        const textLeft = (selector: string) => {
          const text = document.createRange();
          text.selectNodeContents(root.querySelector(selector)!);
          return text.getBoundingClientRect().left;
        };
        return Math.abs(textLeft('h2') - textLeft('[data-component="list-inset-text"]'));
      });
      expect(alignment).toBeLessThanOrEqual(1);
    };
    await expectHeaderAlignment();
    await expect(hostStats).toContainText('Resources');
    await expect(hostStats).toContainText('Storage');
    await expect(hostStats).toContainText('Network');
    await sidebar.screenshot({ path: 'target/visual-captures/hs2-nje8dw-host-stats-wide-light.png' });

    await page.reload();
    await expect(pager).toHaveAttribute('data-page', 'host-stats', { timeout: 30_000 });
    await showProjectSidebarAt(page, 760);
    await expect.poll(selectedPageOffset).toBeLessThanOrEqual(1);
    await expectHeaderAlignment();
    await showProjectSidebarAt(page, 390);
    await expect.poll(selectedPageOffset).toBeLessThanOrEqual(1);
    await expect(hostStats).toBeVisible();
    await expectHeaderAlignment();
    await sidebar.screenshot({ path: 'target/visual-captures/hs2-nje8dw-host-stats-narrow-light.png' });
    await showProjectSidebarAt(page, 1280);
    await expect.poll(selectedPageOffset).toBeLessThanOrEqual(1);
    await page.emulateMedia({ colorScheme: 'dark' });
    await expectHeaderAlignment();
    await sidebar.screenshot({ path: 'target/visual-captures/hs2-nje8dw-host-stats-wide-dark.png' });

    await pager.getByRole('tab', { name: 'Page 1 of 2: Project' }).click();
    await expect(live).toHaveAttribute('data-mode', 'compact');
  } finally {
    await server.stop(page);
  }
});

test('HS2-CYA9RD lines the Live chips up with the resource box border at every width', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await page.routeWebSocket(/.*/, (route) => void route.close());
    await page.setViewportSize({ width: 1440, height: 900 });
    let scenario: 'stalled' | 'attention' = 'stalled';
    await openProject(page, server, () =>
      page.route('**/live-state', (route) => {
        const state = { ...demoLiveState(scenario), store: server.store, checkouts: [server.checkoutId], claims: [] };
        return route.fulfill({ json: { epoch_ms: state.epoch_ms, stores: [state] } });
      }),
    );
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    const aligned = async (label: string) => {
      await expect(live.locator('[data-live-chip]').first()).toBeVisible({ timeout: 30_000 });
      const { box, chips } = await sidebar.evaluate((root) => ({
        box: root.querySelector('[data-host-resource-summary="compact"]')!.getBoundingClientRect().left,
        // The first chip on each line starts the line.
        chips: Array.from(root.querySelectorAll('[data-component="project-live-section"] [data-live-chip]'))
          .map((chip) => chip.getBoundingClientRect())
          .filter((rect, index, all) => index === 0 || all[index - 1]!.top !== rect.top)
          .map((rect) => rect.left),
      }));
      for (const left of chips)
        expect(Math.abs(left - box), `${label}: chip ${left} vs box ${box}`).toBeLessThanOrEqual(1);
    };
    await aligned('1440 stalled');
    // HS2-6T5SGT: a clipped page capture, as below. The first host report rebuilds the compact resource
    // box once, into the paged sidebar, so an element capture can lose its node mid-stability-wait under
    // two WebKit workers ("Element is not attached to the DOM", HS2-VV21SB in the sibling test below).
    await page.screenshot({
      path: testInfo.outputPath('hs2-cya9rd-stalled-1440.png'),
      clip: { x: 0, y: 0, width: 300, height: 320 },
    });
    scenario = 'attention';
    await page.reload();
    await aligned('1440 attention');
    await page.screenshot({
      path: testInfo.outputPath('hs2-cya9rd-attention-1440.png'),
      clip: { x: 0, y: 0, width: 300, height: 320 },
    });
    for (const width of [760, 390, 1440]) {
      await showProjectSidebarAt(page, width);
      await aligned(`${width} attention`);
      await page.screenshot({
        path: testInfo.outputPath(`hs2-cya9rd-attention-${width}.png`),
        clip: { x: 0, y: 0, width: 300, height: 320 },
      });
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await aligned('1440 dark');
    await page.screenshot({
      path: testInfo.outputPath('hs2-cya9rd-attention-1440-dark.png'),
      clip: { x: 0, y: 0, width: 300, height: 320 },
    });
  } finally {
    await server.stop(page);
  }
});

test('HS2-E335AQ names the store volume in Host Stats Storage by its volume name', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const frame = { ...demoHardwareFrame(now), seq: 2 };
    // The server names the store's volume (Rust: e335aq); the page shows that name as reported.
    const snapshot = hostHealthFixture('disks');
    snapshot.sampled_at = new Date(now).toISOString();
    snapshot.valid_until_ms = now + 60_000;
    await page.clock.setFixedTime(now);
    await page.routeWebSocket(/.*/, (route) => void route.close());
    const hardware = await mockHostChannel(page, hostSocketPath(server.checkoutId), {
      [HOST_HARDWARE_TOPIC]: frame,
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await openProject(page, server, async () => {
      await page.route(/\/host-health(\?.*)?$/u, (route) => route.fulfill({ json: snapshot }));
    });
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    await sidebar.getByRole('tab', { name: 'Page 2 of 2: Host Stats' }).click();
    const host = sidebar.locator('[data-host-resource-summary="page"]');
    await expect(host).toBeVisible({ timeout: 30_000 });
    await expect.poll(() => hardware.followers(HOST_HARDWARE_TOPIC)).toBe(1);
    for (const [step, width] of [1440, 760, 390, 1440].entries()) {
      await showProjectSidebarAt(page, width);
      // The paged view slides Host Stats in; capture once it rests.
      await expect
        .poll(async () => {
          const before = (await host.boundingBox())?.x;
          await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(resolve)));
          return before === (await host.boundingBox())?.x;
        })
        .toBe(true);
      const volume = sidebar.getByText('Macintosh HD', { exact: true }).first();
      await volume.scrollIntoViewIfNeeded();
      await expect(volume).toBeInViewport();
      await expect(sidebar.getByText('Ticket store', { exact: true })).toHaveCount(0);
      await sidebar.screenshot({ path: testInfo.outputPath(`hs2-e335aq-${step}-${width}.png`) });
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-7NM16H keeps the Network I/O box readings inside the box without overlap at every width', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const frame = { ...demoHardwareFrame(now), seq: 2 };
    frame.readings!.network = {
      status: 'ready',
      aggregate: { receive_bytes_per_second: 999_900_000, transmit_bytes_per_second: 888_800_000 },
      interfaces: [
        { id: 'en0', name: 'en0', rates: { receive_bytes_per_second: 185_500, transmit_bytes_per_second: 2_900_000 } },
        { id: 'utun7', name: 'utun7', rates: { receive_bytes_per_second: 3_100, transmit_bytes_per_second: 1_400 } },
        {
          id: 'bridge',
          name: 'Thunderbolt Bridge (bridge0)',
          rates: { receive_bytes_per_second: 999_900_000, transmit_bytes_per_second: 888_800_000 },
        },
      ],
    };
    await page.clock.setFixedTime(now);
    await page.routeWebSocket(/.*/, (route) => void route.close());
    await mockHostChannel(page, hostSocketPath(server.checkoutId), {
      [HOST_HARDWARE_TOPIC]: frame,
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await openProject(page, server);
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const host = await openHostStats(sidebar);
    const network = host.locator('[data-host-hardware="network"]');
    const card = network.locator('[aria-label="Active network interfaces"]');
    await expect(card).toBeVisible({ timeout: 30_000 });
    await expect(card.getByText('I/O', { exact: true })).toBeVisible();
    await expect(card.getByText('Network I/O')).toHaveCount(0);
    const check = async (label: string) => {
      const boxes = await card.evaluate(async (root) => {
        await document.fonts.ready;
        const frame = root.getBoundingClientRect();
        // A StableValue's invisible width template (HS2-KJH8H0) is not painted text.
        const painted = Array.from(root.querySelectorAll('[data-component="text"]')).filter(
          (node) => getComputedStyle(node).visibility !== 'hidden',
        );
        const texts = painted.map((node) => {
          const range = document.createRange();
          range.selectNodeContents(node);
          // A truncated name paints only inside its own box, ellipsis included.
          const box = range.getBoundingClientRect(),
            own = node.getBoundingClientRect();
          return {
            text: node.textContent,
            left: Math.max(box.left, own.left),
            right: Math.min(box.right, own.right),
            top: box.top,
            bottom: box.bottom,
          };
        });
        return { frame: { left: frame.left, right: frame.right }, texts };
      });
      for (const text of boxes.texts) {
        if (text.right - text.left === 0) continue;
        expect(text.left, `${label} ${text.text}`).toBeGreaterThanOrEqual(boxes.frame.left);
        expect(text.right, `${label} ${text.text}`).toBeLessThanOrEqual(boxes.frame.right);
      }
      for (const [index, a] of boxes.texts.entries())
        for (const b of boxes.texts.slice(index + 1)) {
          const overlap =
            Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0.5 &&
            Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 0.5;
          expect(overlap, `${label}: "${a.text}" overlaps "${b.text}"`).toBe(false);
        }
    };
    await check('1440');
    await network.screenshot({ path: testInfo.outputPath('hs2-7nm16h-1440-light.png') });
    const separator = page.locator('#app-left-rail').getByRole('separator', { name: 'Resize Sidebar rail' });
    await separator.press('Home');
    await check('narrowest rail');
    await network.screenshot({ path: testInfo.outputPath('hs2-7nm16h-narrow-rail-light.png') });
    for (const width of [760, 390, 1440]) {
      await showProjectSidebarAt(page, width);
      await check(String(width));
      await network.screenshot({ path: testInfo.outputPath(`hs2-7nm16h-${width}-light.png`) });
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await network.screenshot({ path: testInfo.outputPath('hs2-7nm16h-1440-dark.png') });
  } finally {
    await server.stop(page);
  }
});

test('HS2-GM2JXQ scales the AI rate with suffixes and keeps it and its unit inside the resource box', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  const now = Date.now();
  const minute = Math.floor(now / 60_000) * 60_000;
  let tokens = 141_075;
  const state = () => ({
    ...demoLiveState('quiet'),
    store: server.store,
    checkouts: [server.checkoutId],
    claims: [],
    rates: {
      ...demoLiveState('quiet').rates,
      tokens: { window_minutes: 1, minutes: [{ start_ms: minute, tokens }], peak_per_minute: tokens },
    },
  });
  try {
    await page.routeWebSocket(/.*/, (route) => void route.close());
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: 1440, height: 900 });
    await openProject(page, server, () =>
      page.route('**/live-state', (route) => {
        const live = state();
        return route.fulfill({ json: { epoch_ms: live.epoch_ms, stores: [live] } });
      }),
    );
    const resources = page.locator('#app-left-rail').locator('[data-host-resource-summary="compact"]');
    const inside = async (name: string, value: string) => {
      const ai = resources.getByRole('region', { name, exact: true });
      await expect(ai).toBeVisible({ timeout: 30_000 });
      await expect(ai.locator('[data-ai-rate-value]')).toHaveText(value);
      // HS2-010N02: let fonts settle before resolving a card that can be replaced during the wait.
      await page.evaluate(async () => {
        await document.fonts.ready;
      });
      const measure = () =>
        ai.evaluate((metric, expectedValue) => {
          const card = metric.closest('[data-host-resource-summary="compact"]'),
            valueElement = metric.querySelector('[data-ai-rate-value]'),
            unitElement = valueElement?.nextElementSibling;
          if (!card?.isConnected || !valueElement || !unitElement || valueElement.textContent.trim() !== expectedValue)
            return null;
          const bounds = (element: Element) => {
            const range = document.createRange();
            range.selectNodeContents(element);
            return range.getBoundingClientRect();
          };
          const box = card.getBoundingClientRect(),
            number = bounds(valueElement),
            unit = bounds(unitElement);
          if (box.width <= 0 || box.height <= 0 || number.width <= 0 || unit.width <= 0) return null;
          return { box, number, unit };
        }, value);
      const sample: { value: Awaited<ReturnType<typeof measure>> } = { value: null };
      await expect
        .poll(
          async () => {
            sample.value = await measure();
            return sample.value !== null;
          },
          { message: `${name} has rendered text geometry in one mounted card` },
        )
        .toBe(true);
      const geometry = sample.value!;
      for (const line of [geometry.number, geometry.unit]) {
        expect(line.left).toBeGreaterThan(geometry.box.left + 2);
        expect(line.right).toBeLessThan(geometry.box.right - 2);
      }
      // The unit wraps under the value, both centered in the AI column.
      expect(geometry.unit.top).toBeGreaterThanOrEqual(geometry.number.bottom - 1);
      expect(
        Math.abs((geometry.unit.left + geometry.unit.right) / 2 - (geometry.number.left + geometry.number.right) / 2),
      ).toBeLessThan(2);
    };
    for (const [count, name, value] of [
      [141_075, 'AI: 141075 fresh tok/min', '141K'],
      [2_400_000, 'AI: 2400000 fresh tok/min', '2.4M'],
      [1_200_000_000_000, 'AI: 1200000000000 fresh tok/min', '1.2T'],
      [999, 'AI: 999 fresh tok/min', '999'],
    ] as const) {
      tokens = count;
      await page.reload();
      await inside(name, value);
    }
    tokens = 141_075;
    await page.reload();
    await inside('AI: 141075 fresh tok/min', '141K');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await resources.screenshot({ path: testInfo.outputPath(`hs2-gm2jxq-wide-${scheme}.png`) });
    }
    await page.emulateMedia({ colorScheme: 'light' });
    const separator = page.locator('#app-left-rail').getByRole('separator', { name: 'Resize Sidebar rail' });
    await separator.press('Home');
    await inside('AI: 141075 fresh tok/min', '141K');
    await resources.screenshot({ path: testInfo.outputPath('hs2-gm2jxq-narrow-rail.png') });
    await showProjectSidebarAt(page, 390);
    await inside('AI: 141075 fresh tok/min', '141K');
    await resources.screenshot({ path: testInfo.outputPath('hs2-gm2jxq-phone.png') });
    await showProjectSidebarAt(page, 1440);
    await inside('AI: 141075 fresh tok/min', '141K');
  } finally {
    await server.stop(page);
  }
});

test('HS2-7TCXXW keeps compact Project resource values distinct at narrow rail widths', async ({ page }, testInfo) => {
  const server = await realTicketServer();
  try {
    const snapshot = demoHostHealth('normal');
    const now = Date.now();
    snapshot.sampled_at = new Date(now).toISOString();
    snapshot.valid_until_ms = now + 60_000;
    snapshot.signals.cpu.busy_percent = null;
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    await openProject(page, server, () => page.route('**/host-health', (route) => route.fulfill({ json: snapshot })));
    const rail = page.locator('#app-left-rail');
    const resources = rail.locator('[data-host-resource-summary="compact"]');
    const tabs = rail.getByRole('tablist', { name: 'Project sidebar pages' });
    const separator = rail.getByRole('separator', { name: 'Resize Sidebar rail' });
    const assertDistinctValues = async () => {
      await expect(resources.getByRole('region', { name: 'AI: 0 fresh tok/min', exact: true })).toBeVisible();
      const { cardLeft, cardRight, values } = await resources.evaluate(async (card) => {
        await document.fonts.ready;
        const box = card.getBoundingClientRect();
        const values = Array.from(card.querySelectorAll('section[aria-label]')).map((metric) => {
          const range = document.createRange();
          range.selectNodeContents(metric.lastElementChild!);
          const { left, right } = range.getBoundingClientRect();
          return { left, right };
        });
        return { cardLeft: box.left, cardRight: box.right, values };
      });
      expect(values).toHaveLength(4);
      for (const [index, reading] of values.entries()) {
        expect(reading.left).toBeGreaterThan(cardLeft + 4);
        expect(reading.right).toBeLessThan(cardRight - 4);
        const next = values.at(index + 1);
        if (next) expect(next.left - reading.right).toBeGreaterThan(2);
      }
    };
    await expect(separator).toHaveAttribute('aria-valuenow', '272');
    await expect(resources.getByRole('region', { name: 'CPU: Unavailable', exact: true })).toBeVisible();
    await expect(resources.getByRole('region', { name: 'GPU: Unavailable', exact: true })).toBeVisible();
    await expect(resources.getByRole('region', { name: 'RAM: Unavailable', exact: true })).toBeVisible();
    // HS2-VV21SB: this sample reports no CPU or memory, so the Unavailable regions also show before the
    // first report arrives; that report rebuilds the box once, into the paged sidebar. Its pages are the
    // real arrival state, and samples after it morph the same box (project-sidebar.dom.test.ts).
    await expect(tabs).toBeVisible();
    await resources.screenshot({ path: testInfo.outputPath('compact-rail-default-1440.png') });
    await assertDistinctValues();

    await separator.press('Home');
    await expect(separator).toHaveAttribute('aria-valuenow', '250');
    snapshot.signals.memory.available_bytes = 16 * 1024 ** 3;
    snapshot.signals.memory.total_bytes = 32 * 1024 ** 3;
    await page.reload();
    await expect(resources.getByRole('region', { name: 'RAM: 50%', exact: true })).toBeVisible();
    await expect(
      resources.getByRole('region', { name: 'CPU: Unavailable', exact: true }).getByText('N/A'),
    ).toBeVisible();
    await expect(
      resources.getByRole('region', { name: 'GPU: Unavailable', exact: true }).getByText('N/A'),
    ).toBeVisible();
    await page.emulateMedia({ colorScheme: 'dark' });
    for (const [step, width] of [1440, 1100, 390, 1440].entries()) {
      await showProjectSidebarAt(page, width);
      if (!isMobileViewport(width)) await expect(separator).toHaveAttribute('aria-valuenow', '250');
      await assertDistinctValues();
      await resources.screenshot({ path: testInfo.outputPath(`compact-rail-${step}-${width}.png`) });
    }
    await expect(resources.getByRole('region', { name: 'RAM: 50%', exact: true })).toBeVisible();
    const statsTab = tabs.getByRole('tab', { name: 'Page 2 of 2: Host Stats' });
    await statsTab.click();
    await expect(statsTab).toHaveAttribute('aria-selected', 'true');
    const detailed = rail.locator('[data-host-resource-summary="page"]');
    await expect(
      detailed.getByRole('region', { name: 'GPU: Unavailable', exact: true }).getByText('Unavailable'),
    ).toBeVisible();
  } finally {
    await server.stop(page);
  }
});

// HS2-57BYEA: `main` CI reported to the real server (POST ci-status, HS2-M8HHEA) reaches the Live section
// through the change stream: a failing run is a danger chip, wide to medium to wide. A passing one shows
// nothing: the Live line is passive and has no expanded rows (HS2-NJE8DW).
test('project sidebar Live section shows reported main CI as a chip only when it fails (HS2-57BYEA)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server);
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    await expect(live).toHaveAttribute('data-mode', 'compact', { timeout: 30_000 });
    await expect(live.locator('[data-live-chip="ci"]')).toHaveCount(0);

    const now = Date.now();
    const report = (status: 'failure' | 'success', sha: string, startedMinutesAgo: number) =>
      server.request(`/checkouts/${server.checkoutId}/ci-status`, 'POST', {
        status,
        branch: 'main',
        sha,
        workflow: 'CI',
        started_at_ms: now - startedMinutesAgo * 60_000,
        finished_at_ms: now - (startedMinutesAgo - 6) * 60_000,
      });
    await report('failure', '9f8e7d6c5b4a', 18);
    const chip = live.locator('[data-live-chip="ci"]');
    await expect(chip).toBeVisible({ timeout: 30_000 });
    await expect(chip).toHaveAttribute('title', 'main CI failed · 9f8e7d6');
    await expect(chip).toHaveAttribute('data-tone', 'danger');
    await expect(chip.locator('[data-lucide="circle-x"]')).toBeVisible();
    await page.mouse.move(640, 880);
    for (const width of [1280, 1024, 1280]) {
      await page.setViewportSize({ width, height: 900 });
      await expect(chip).toBeVisible();
      await live.screenshot({ path: `target/visual-captures/hs2-57byea-ci-chip-compact-${width}.png` });
    }

    // A newer passing run clears the chip, and the passive line offers no detail toggle (HS2-NJE8DW).
    await report('success', '1a2b3c4d5e6f', 8);
    await expect(chip).toHaveCount(0, { timeout: 30_000 });
    await expect(live.getByRole('button', { name: /^Show live details/ })).toHaveCount(0);
    await expect(live.locator('[data-live-row]')).toHaveCount(0);
    await expect(live).toHaveAttribute('data-mode', 'compact');
  } finally {
    await server.stop(page);
  }
});

// HS2-505PHC: the compact `main` CI chip names itself. A running run reported to the real server reads
// `CI · m:ss` from its reported start and advances each second from the render-only display clock without a
// single request; queued and failed runs read `CI · queued` and `CI failed`. Captured wide, medium, narrow,
// and wide again, in light and dark.
// HS2-RV6YTR: the AI graph's six-minute axis ends at the gauges' own render time, so the line slides left
// on each host gauge tick, from data already pushed. The test publishes one CPU frame for each gauge tick.
// HS2-G3FYYM, HS2-2W0XBE: drawn history only slides. Every point of the previous tick reappears 2 s further
// left at the same height, and the line ends at the newest complete 10 s bucket, just short of the right edge.
test('HS2-RV6YTR slides the sidebar AI graph on the host gauge tick without requests', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  // Twenty seconds into a minute, so ticks a few seconds apart stay inside it.
  const minute = Math.floor(Date.now() / 60_000) * 60_000;
  let now = minute + 20_000;
  const state = () => ({
    ...demoLiveState('quiet'),
    store: server.store,
    checkouts: [server.checkoutId],
    claims: [],
    rates: {
      ...demoLiveState('quiet').rates,
      tokens: {
        window_minutes: 5,
        minutes: [6, 5, 4, 3, 2, 1, 0].map((ago, index) => ({
          start_ms: minute - ago * 60_000,
          tokens: [800, 1200, 400, 1600, 900, 1400, 300][index],
        })),
        peak_per_minute: 1600,
        // Eight minutes of 10 s buckets, the current one filling; the largest burst is mid-window.
        bucket_ms: 10_000,
        buckets: Array.from({ length: 48 }, (_, index) => ({
          start_ms: minute - 7 * 60_000 + index * 10_000,
          tokens: index === 26 ? 2_400 : [0, 300, 120, 0, 450, 80][index % 6],
        })).filter((bucket) => defined(bucket.tokens) > 0),
      },
    },
  });
  const frame = (seq: number, busyPercent: number): HostCpuFrame => ({
    seq,
    status: 'live',
    busy_percent: busyPercent,
    core_percent: [],
    sampled_at: new Date(now).toISOString(),
    interval_ms: 2_000,
  });
  const requests: string[] = [];
  page.on('request', (request) => {
    const url = new URL(request.url());
    if (url.pathname.startsWith('/__hotsheet/')) requests.push(url.pathname);
  });
  try {
    await page.routeWebSocket(/.*/, (route) => void route.close());
    const hostCpu = await mockHostChannel(page, hostSocketPath(server.checkoutId), {
      [HOST_CPU_TOPIC]: frame(1, 20),
    });
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: 1440, height: 900 });
    await openProject(page, server, async () => {
      await page.route('**/live-state', (route) => {
        const live = state();
        return route.fulfill({ json: { epoch_ms: live.epoch_ms, stores: [live] } });
      });
    });
    const resources = page.locator('#app-left-rail').locator('[data-host-resource-summary="compact"]'),
      line = resources.locator('.host-resource-summary__ai polyline'),
      graph = resources.locator('.host-resource-summary__ai'),
      cpu = resources.getByRole('region', { name: /^CPU: / }),
      points = () => line.getAttribute('points'),
      parsePoints = (value: string | null) =>
        (value ?? '').split(' ').map((point) => point.split(',').map(Number) as [number, number]);
    await expect(cpu).toHaveAccessibleName('CPU: 20%', { timeout: 30_000 });
    // The line ends at the newest complete bucket: within 12 s (4 units) of the right edge.
    const ends = /^0,[\d.]+ .* 11[6-9](\.\d+)?,[\d.]+$/u;
    await expect(line).toHaveAttribute('points', ends);
    const label = await graph.getAttribute('aria-label'),
      before = requests.filter((path) => path.endsWith('/live-state')).length;
    // Three gauge ticks two seconds apart: on each, the CPU value and the AI line change together.
    for (const [index, percent] of [30, 40, 50].entries()) {
      const previous = await points();
      now += 2_000;
      await page.clock.setFixedTime(now);
      hostCpu.publish(HOST_CPU_TOPIC, frame(index + 2, percent));
      await expect(cpu).toHaveAccessibleName(`CPU: ${percent}%`);
      await expect.poll(points).not.toBe(previous);
      // Every point but the cut at the left edge moved left by 2 s of a 360 s, 120-unit window (about
      // 0.67 units) at the same height, or left the window.
      const next = parsePoints(await points());
      for (const [x, y] of parsePoints(previous).slice(1)) {
        if (x - 2 / 3 < 0.02) continue;
        expect(next.some(([nx, ny]) => Math.abs(x - nx - 2 / 3) < 0.02 && ny === y)).toBe(true);
      }
      await expect(line).toHaveAttribute('points', ends);
    }
    // The label stays put, and drawing asked for nothing: no live-state read since the first draw.
    await expect(graph).toHaveAttribute('aria-label', label!);
    expect(requests.filter((path) => path.endsWith('/live-state'))).toHaveLength(before);
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      await resources.screenshot({ path: testInfo.outputPath(`hs2-rv6ytr-wide-${scheme}.png`) });
    }
    await page.emulateMedia({ colorScheme: 'light' });
    for (const width of [1024, 390, 1440]) {
      await showProjectSidebarAt(page, width);
      await expect(line).toHaveAttribute('points', ends);
      await resources.screenshot({ path: testInfo.outputPath(`hs2-rv6ytr-${width}.png`) });
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-505PHC labels the Live CI chip with its elapsed time and ticks without requests', async ({
  page,
}, testInfo) => {
  test.setTimeout(150_000);
  const fixture = await watchedCiFixture();
  const { server } = fixture;
  try {
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    // One ordered log of the page's requests and of the change deliveries that may cause one. A delivery is
    // logged before the page receives it, so any request it causes follows it here (HS2-WGPTMS).
    const requests: string[] = [],
      jobsChanged = 'DELIVERED jobs_changed';
    const delivered = (events: Array<{ kind: string; store?: string }>) => {
      if (events.some((event) => event.kind === 'jobs_changed' && event.store === server.checkoutId))
        requests.push(jobsChanged);
    };
    // The tickets channel is piped to the server, and each frame it sends is logged before the page
    // gets it. A long poll here could reach the dev bridge past the spec's proxy, whose 404 read as a
    // lost session once the channel owns the stream lifecycle (HS2-XJ0KD6). The host channel is piped
    // too: the server mirrors each CI report as `live_state` there, with synthetic hardware beside it.
    await routeProjectChangeSocket(page, server, server.checkoutId, (route) => {
      const send = route.send.bind(route);
      route.send = (message) => {
        const frame = typeof message === 'string' ? tryParseJson(message) : undefined;
        if (isRecord(frame) && frame.type === 'event' && isRecord(frame.data))
          delivered([frame.data as { kind: string; store?: string }]);
        send(message);
      };
    });
    // Any other project socket stays refused, so a legacy change stream the client still runs keeps
    // to its long poll, whose deliveries `openProject` observes below.
    const projectApi = `/__hotsheet/project-api/${encodeURIComponent(server.checkoutId)}/`;
    await page.routeWebSocket(
      (url) => url.pathname.startsWith(projectApi) && !url.pathname.includes('/rt/'),
      (route) => void route.close(),
    );
    const hardware = await mockHostChannel(
      page,
      hostSocketPath(server.checkoutId),
      { [HOST_HARDWARE_TOPIC]: demoHardwareFrame(Date.now()) },
      [],
      (socket) => openUpstreamSocket(socket, serverHostChannel(server)),
    );
    await page.setViewportSize({ width: 1280, height: 900 });
    page.on('request', (request) => {
      const url = new URL(request.url());
      if (url.pathname.startsWith('/__hotsheet/')) requests.push(`${request.method()} ${url.pathname}`);
    });
    await openProject(page, server, undefined, server.checkoutId, (path, body) => {
      // A change long poll: the tickets channel's (each event's payload under `data`) or, while the client
      // still runs it, the legacy stream's (HS2-SEZK6F).
      if (!path.split('?')[0]!.endsWith('/poll')) return;
      let events: Array<{ kind: string; store?: string }>;
      try {
        events = ((JSON.parse(body.toString()) as { events?: Array<{ data?: unknown }> }).events ?? []).map(
          (event) => (event.data ?? event) as { kind: string; store?: string },
        );
      } catch {
        return;
      }
      delivered(events);
    });
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    await expect(live).toHaveAttribute('data-mode', 'compact', { timeout: 30_000 });
    await expect.poll(() => hardware.followers(HOST_HARDWARE_TOPIC)).toBe(1);
    const chip = live.locator('[data-live-chip="ci"]'),
      // The run has a page, so the chip is a link with its own hover title (HS2-P46CQ5, HS2-AS98S9).
      hint = chip;
    await expect(chip).toHaveCount(0);

    // Queued first: a word, no clock. (A later report only replaces it when it did not start earlier.)
    await fixture.report(1, 'CI', 'queued', Date.now() - 90_000);
    await expect(chip).toHaveText('CI · queued', { timeout: 30_000 });
    await expect(hint).toHaveAttribute('title', 'main CI queued · 9f8e7d6');
    await expect(chip.locator('[data-lucide="clock"]')).toBeVisible();

    // Running from a start 65 seconds ago: `CI · 1:05` or a second or two later, then it counts up.
    await fixture.report(1, 'CI', 'in_progress', Date.now() - 65_000);
    await expect(chip).toHaveText(/^CI · 1:0\d$/u, { timeout: 30_000 });
    await expect(chip).toHaveAttribute('data-tone', 'neutral');
    await expect(hint).toHaveAttribute('title', /^main CI running for 1:\d\d · 9f8e7d6$/u);
    await expect(chip.locator('[data-lucide="loader-circle"]')).toBeVisible();
    const seconds = async () => {
      const match = /(\d+):(\d\d)$/u.exec((await chip.textContent()) ?? '');
      return match ? Number(match[1]) * 60 + Number(match[2]) : Number.NaN;
    };
    // Watch three ticks: the clock adds no request, so the only traffic is the change streams' own long
    // polls (only the legacy stream's: the channels use their sockets) and what their deliveries cause. The running report starts the real
    // Job monitor's CI watch, whose `jobs_changed` events re-read the Jobs list; under load they land while
    // the chip ticks (HS2-WGPTMS), so each Jobs read must follow its own delivery. Anything else is a defect.
    await expect.poll(seconds).toBeGreaterThan(await seconds());
    const quietFrom = requests.length,
      firstTick = await seconds();
    await expect.poll(seconds, { timeout: 10_000 }).toBeGreaterThanOrEqual(firstTick + 3);
    const ticked = requests.slice(),
      whileTicking = ticked.slice(quietFrom),
      unexplained: string[] = [];
    testInfo.annotations.push({ type: 'requests-while-ticking', description: whileTicking.join(', ') });
    let undelivered = 0;
    ticked.forEach((entry, index) => {
      if (entry === jobsChanged) undelivered++;
      // The change long polls themselves (HS2-SEZK6F).
      else if (/^GET \/__hotsheet\/project-api\/[^/]+\/(?:.+\/)?poll$/u.test(entry)) return;
      else if (/^GET \/__hotsheet\/project-api\/[^/]+\/checkouts\/[^/]+\/jobs$/u.test(entry) && undelivered > 0)
        undelivered--;
      else if (index >= quietFrom) unexplained.push(entry);
    });
    expect(unexplained).toEqual([]);

    await page.mouse.move(640, 880);
    const capture = async (name: string) => {
      await live.screenshot({ path: `target/visual-captures/hs2-505phc-${name}.png` });
    };
    for (const width of [1280, 1024, 390, 1280]) {
      await showProjectSidebarAt(page, width);
      await expect(chip).toBeVisible();
      await expect(chip).toHaveText(/^CI · \d+:\d\d$/u);
      // The label stays on one line inside the badge at every width.
      const box = await chip.boundingBox();
      expect(box?.height ?? 0).toBeLessThan(32);
      await capture(`running-${width}`);
      if (width === 1280) {
        const sidebarBox = await sidebar.boundingBox();
        if (sidebarBox)
          await page.screenshot({
            path: 'target/visual-captures/hs2-505phc-running-sidebar-top.png',
            clip: {
              x: sidebarBox.x,
              y: sidebarBox.y,
              width: sidebarBox.width,
              height: Math.min(420, sidebarBox.height),
            },
          });
      }
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await capture('running-dark-1280');

    // Failed: a word in the danger tone, and the clock stops.
    const now = Date.now();
    await fixture.report(1, 'CI', 'failure', now - 65_000, now - 1_000);
    await expect(chip).toHaveText('CI failed', { timeout: 30_000 });
    await expect(chip).toHaveAttribute('data-tone', 'danger');
    await expect(chip.locator('[data-lucide="circle-x"]')).toBeVisible();
    await capture('failed-dark-1280');
    await page.emulateMedia({ colorScheme: 'light' });
    await capture('failed-1280');
  } finally {
    await fixture.stop(page);
  }
});

test('HS2-JR5ADM leaves the branch row fixed when the CI clock changes format @ci-webkit', async ({
  page,
  browserName,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  const reportedAt = Date.now(),
    startedAt = reportedAt - 65_000,
    runUrl = 'https://github.com/acme/widgets/actions/runs/43';
  const state = {
    ...demoLiveState('attention'),
    store: server.store,
    checkouts: [server.checkoutId],
    claims: [],
    ci_runs: demoLiveCiRuns('running').flatMap((run) => {
      const report = { ...run, checkout: server.checkoutId, started_at_ms: startedAt, reported_at_ms: reportedAt };
      return [report, { ...report, workflow: 'Platforms', run_url: runUrl }];
    }),
  };
  try {
    await page.routeWebSocket(/.*/, (route) => void route.close());
    await page.clock.setFixedTime(startedAt + 65_000);
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server, async () => {
      await page.route('**/live-state', (route) =>
        route.fulfill({ json: { epoch_ms: state.epoch_ms, stores: [state] } }),
      );
      await page.route('**/repository/status', (route) =>
        route.fulfill({ json: { initialized: true, branch: 'main' } }),
      );
    });
    const sidebar = page.getByRole('region', { name: 'Project sidebar' }).first(),
      live = sidebar.locator('[data-component="project-live-section"]'),
      chip = live.locator('[data-live-chip="ci"]').filter({ hasText: /^CI · /u }),
      linkedChip = live.getByRole('link', { name: /^Platforms · /u }),
      waiting = live.locator('[data-live-chip="waiting"]'),
      branch = sidebar.locator('[data-component="repository-summary"]');
    await expect(branch).toContainText('main');
    await expect(waiting).toBeVisible();
    await expect(chip).toHaveText('CI · 1:05');
    await expect(linkedChip).toHaveAttribute('href', runUrl);
    // HS2-T1N4H8: the runs share the one flow row with Needs you instead of a line each.
    await expect(live.locator('[data-live-ci-line]')).toHaveCount(0);
    await expect(live.locator('[data-live-compact-row] [data-live-chip="ci"]')).toHaveCount(2);
    await expect(waiting).toBeVisible();
    const branchTop = (await branch.boundingBox())!.y;
    for (const [seconds, face] of [
      [71, '1:11'],
      [599, '9:59'],
      [600, '10:00'],
      [3599, '59:59'],
      [3600, '1:00:00'],
    ] as const) {
      await page.clock.setFixedTime(startedAt + seconds * 1_000);
      await expect(chip).toHaveText(`CI · ${face}`);
      await expect(linkedChip).toHaveText(`Platforms · ${face}`);
      expect((await branch.boundingBox())!.y).toBeCloseTo(branchTop, 1);
      if (seconds >= 599)
        await sidebar.screenshot({ path: `target/visual-captures/hs2-jr5adm-${browserName}-${seconds}.png` });
    }
    for (const [index, width] of [1024, 390, 1280].entries()) {
      await showProjectSidebarAt(page, width);
      await expectProjectSidebarLayout(page, true);
      await expect(live).toHaveAttribute('data-mode', 'compact');
      const rail = (await sidebar.boundingBox())!;
      for (const badge of [chip, linkedChip]) {
        await expect(badge).toBeVisible();
        const bounds = (await badge.boundingBox())!;
        expect(bounds.x + bounds.width).toBeLessThanOrEqual(rail.x + rail.width);
      }
      await sidebar.screenshot({ path: `target/visual-captures/hs2-jr5adm-${browserName}-${index}-${width}.png` });
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await sidebar.screenshot({ path: `target/visual-captures/hs2-jr5adm-${browserName}-dark.png` });
  } finally {
    await server.stop(page);
  }
});

/**
 * Each Live chip in DOM order with its box, and the flow row's content box. A chip may start a new
 * line only when it would not have fit after the previous chip on the line above (HS2-T1N4H8).
 */
const liveFlow = (live: Locator) =>
  live.evaluate((section) => {
    const row = section.querySelector<HTMLElement>('[data-live-compact-row]');
    // HS2-B08M4X: the section can be replaced after the waiting pill was visible. A stale
    // element has zero geometry and empty computed padding, even if its markup still has pills.
    if (!row?.isConnected || row.getClientRects().length === 0) return null;
    const style = getComputedStyle(row),
      box = row.getBoundingClientRect(),
      left = box.left + parseFloat(style.paddingLeft),
      right = box.right - parseFloat(style.paddingRight);
    if (box.width <= 0 || box.height <= 0 || !Number.isFinite(left) || !Number.isFinite(right)) return null;
    return {
      left,
      right,
      gap: parseFloat(style.columnGap) || 0,
      chips: Array.from(row.querySelectorAll<HTMLElement>('[data-live-chip]')).map((chip) => {
        const rect = chip.getBoundingClientRect();
        return { kind: chip.dataset.liveChip, top: rect.top, left: rect.left, right: rect.right, width: rect.width };
      }),
    };
  });

test('HS2-T1N4H8 flows the compact Live pills side by side and wraps only when needed', async ({ page }, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  const reportedAt = Date.now(),
    startedAt = reportedAt - 65_000;
  let runs: ReturnType<typeof demoLiveCiRuns> = demoLiveCiRuns('failed').map((run) => ({
    ...run,
    checkout: server.checkoutId,
    reported_at_ms: reportedAt,
    run_url: 'https://github.com/acme/widgets/actions/runs/41',
  }));
  const state = () => ({
    ...demoLiveState('attention'),
    store: server.store,
    checkouts: [server.checkoutId],
    claims: [],
    ci_runs: runs,
  });
  try {
    await page.routeWebSocket(/.*/, (route) => void route.close());
    await page.setViewportSize({ width: 1440, height: 900 });
    await openProject(page, server, () =>
      page.route('**/live-state', (route) => {
        const current = state();
        return route.fulfill({ json: { epoch_ms: current.epoch_ms, stores: [current] } });
      }),
    );
    const rail = page.locator('#app-left-rail'),
      sidebar = page.locator('section[aria-label="Project sidebar"]').first(),
      live = sidebar.locator('[data-component="project-live-section"]'),
      separator = rail.getByRole('separator', { name: 'Resize Sidebar rail' });
    const flows = async (label: string) => {
      await expect(live.locator('[data-live-chip="waiting"]')).toBeVisible({ timeout: 30_000 });
      const sample: { value: Awaited<ReturnType<typeof liveFlow>> } = { value: null };
      await expect
        .poll(
          async () => {
            sample.value = await liveFlow(live);
            return sample.value !== null;
          },
          { message: `${label}: Live row has connected, rendered geometry` },
        )
        .toBe(true);
      const flow = sample.value!;
      expect(flow.chips.length, label).toBeGreaterThan(1);
      for (const [index, chip] of flow.chips.entries()) {
        // Every chip, truncated or not, stays inside the row.
        expect(chip.left, `${label}: ${chip.kind} start`).toBeGreaterThanOrEqual(flow.left - 1);
        expect(chip.right, `${label}: ${chip.kind} end`).toBeLessThanOrEqual(flow.right + 1);
        const previous = flow.chips.at(index - 1);
        if (index === 0 || !previous || Math.abs(previous.top - chip.top) <= 2) continue;
        // A chip on a new line did not fit after the previous one.
        expect(previous.right + flow.gap + chip.width, `${label}: ${chip.kind} wrapped early`).toBeGreaterThan(
          flow.right,
        );
      }
      return flow;
    };
    // The reviewed case: Needs you and one failed CI run share the first line.
    await expect(separator).toHaveAttribute('aria-valuenow', '272');
    const reviewed = await flows('272 failed');
    expect(reviewed.chips.map((chip) => chip.kind)).toEqual(['waiting', 'ci']);
    expect(Math.abs(defined(reviewed.chips[0]).top - defined(reviewed.chips[1]).top)).toBeLessThanOrEqual(2);
    await live.screenshot({ path: testInfo.outputPath('hs2-t1n4h8-failed-272.png') });
    await separator.press('Home');
    await expect(separator).toHaveAttribute('aria-valuenow', '250');
    await flows('250 failed');
    await live.screenshot({ path: testInfo.outputPath('hs2-t1n4h8-failed-250.png') });
    // Several runs, one with a long workflow name: they wrap only when needed and a long chip truncates.
    runs = [
      ...runs,
      ...demoLiveCiRuns('running').flatMap((run) => {
        const report = { ...run, checkout: server.checkoutId, started_at_ms: startedAt, reported_at_ms: reportedAt };
        return [
          { ...report, workflow: 'Platforms' },
          {
            ...report,
            workflow: 'Nightly cross-platform release candidate packaging',
            run_url: 'https://github.com/acme/widgets/actions/runs/42',
          },
        ];
      }),
    ];
    await page.reload();
    await expect(live.locator('[data-live-chip="ci"]')).toHaveCount(3, { timeout: 30_000 });
    for (const [step, width] of [1440, 1024, 390, 1440].entries()) {
      await showProjectSidebarAt(page, width);
      await flows(`several ${width}`);
      await live.screenshot({ path: testInfo.outputPath(`hs2-t1n4h8-several-${step}-${width}.png`) });
    }
    for (let step = 0; step < 12; step += 1) await separator.press('ArrowRight');
    const widened = Number(await separator.getAttribute('aria-valuenow'));
    expect(widened).toBeGreaterThan(300);
    await flows(`several rail ${widened}`);
    await live.screenshot({ path: testInfo.outputPath(`hs2-t1n4h8-several-rail-${widened}.png`) });
    await page.emulateMedia({ colorScheme: 'dark' });
    await flows('several dark');
    await live.screenshot({ path: testInfo.outputPath(`hs2-t1n4h8-several-dark.png`) });
  } finally {
    await server.stop(page);
  }
});

// HS2-D3JJ49 (replacing HS2-CC7TCB's `CI · unknown`): a run reported running by a reporter nothing follows is
// believed for 2 h after its report; then it cannot be verified and the Live section shows nothing for it, in
// both modes, and the display clock stops. The browser clock is moved past the bound instead of waiting; the
// server stamps the report time and its `verify_by_ms` itself.
test('HS2-D3JJ49 shows nothing for a running CI report that can no longer be verified', async ({
  page,
  browserName,
}) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  try {
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server);
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    await expect(live).toHaveAttribute('data-mode', 'compact', { timeout: 30_000 });
    const chip = live.locator('[data-live-chip="ci"]');

    // Reported running, 5 minutes in, by a reporter that never reports again and no watch follows.
    const answer = await server.request<{ follow: string; ci: { verification: string; verify_by_ms: number | null } }>(
      `/checkouts/${server.checkoutId}/ci-status`,
      'POST',
      {
        status: 'in_progress',
        branch: 'main',
        sha: '8f6c8d81f0a1',
        workflow: 'CI',
        started_at_ms: Date.now() - 5 * 60_000,
      },
    );
    expect(answer.follow).toBe('none');
    expect(answer.ci).toMatchObject({ verification: 'unverifiable', verify_by_ms: null });
    const snapshot = await server.request<{ stores: { ci_runs: unknown[] }[] }>('/live-state');
    expect(snapshot.stores[0]?.ci_runs).toEqual([]);
    for (const width of [1280, 1024, 390, 1280]) {
      await showProjectSidebarAt(page, width);
      await expect(chip).toHaveCount(0);
      // The passive line has nothing to show, so it has no height of its own (HS2-NJE8DW): capture the sidebar.
      await sidebar.screenshot({ path: `target/visual-captures/hs2-d3jj49-${browserName}-unfollowed-${width}.png` });
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await sidebar.screenshot({ path: `target/visual-captures/hs2-d3jj49-${browserName}-unfollowed-dark-1280.png` });
    // A later verified report is still stored and served; a passing one shows no chip on the passive line.
    await server.request(`/checkouts/${server.checkoutId}/ci-status`, 'POST', {
      status: 'success',
      branch: 'main',
      sha: '8f6c8d81f0a1',
      workflow: 'CI',
      finished_at_ms: Date.now(),
    });
    await expect
      .poll(async () => (await server.request<{ stores: { ci_runs: unknown[] }[] }>('/live-state')).stores[0]?.ci_runs)
      .toHaveLength(1);
    await expect(chip).toHaveCount(0);
    await expect(live.locator('[data-live-row]')).toHaveCount(0);
  } finally {
    await server.stop(page);
  }
});

// HS2-D3JJ49: several runs in flight (two workflows of one push) each get their own chip and expanded row in the
// shipped sidebar, named by their workflow, and each ticks. Captured wide, medium, narrow and wide again, light
// and dark, in Chromium and WebKit.
test('HS2-D3JJ49 shows each running CI run as its own chip @ci-webkit', async ({ page, browserName }) => {
  test.setTimeout(150_000);
  const fixture = await watchedCiFixture();
  const { server } = fixture;
  try {
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server);
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    await expect(live).toHaveAttribute('data-mode', 'compact', { timeout: 30_000 });
    const chips = live.locator('[data-live-chip="ci"]');
    await fixture.report(1, 'CI', 'in_progress', Date.now() - 65_000);
    await fixture.report(2, 'Platforms', 'in_progress', Date.now() - 190_000);
    await expect(chips).toHaveCount(2, { timeout: 30_000 });
    const platforms = chips.filter({ hasText: /^Platforms · \d+:\d\d$/u }),
      ci = chips.filter({ hasText: /^CI · \d+:\d\d$/u });
    // The passive Live line has no detail toggle (HS2-NJE8DW).
    await expect(live.getByRole('button', { name: /^Show live details/ })).toHaveCount(0);
    await expect(platforms).toHaveCount(1);
    await expect(ci).toHaveCount(1);
    // A CI chip whose run has a page is a link carrying its own hover title (HS2-AS98S9, KF-AYF812).
    await expect(platforms).toHaveAttribute('title', /^main Platforms running for \d+:\d\d · 9f8e7d6$/u);
    await expect(platforms).toHaveAttribute('data-ci-clear-workflow', 'Platforms');
    // Both clocks tick.
    const before = await platforms.textContent();
    await expect(platforms).not.toHaveText(before ?? '', { timeout: 5_000 });

    await page.mouse.move(640, 880);
    const capture = async (name: string) => {
      await live.screenshot({ path: `target/visual-captures/hs2-d3jj49-${browserName}-${name}.png` });
    };
    for (const width of [1280, 1024, 390, 1280]) {
      await showProjectSidebarAt(page, width);
      await expect(chips).toHaveCount(2);
      for (const each of await chips.all()) {
        const box = await each.boundingBox();
        expect(box?.height ?? 0).toBeLessThan(32);
      }
      await capture(`chips-${width}`);
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await capture('chips-dark-1280');
  } finally {
    await fixture.stop(page);
  }
});

// HS2-7PSBHQ, HS2-D3JJ49: Clear CI Status applies per run. Right-clicking one run's chip offers that run; the real
// server forgets it and the pushed live state removes only its chip. Right-clicking elsewhere on the section, or
// the context-menu key on its focused toggle, lists each shown run by name. Captured wide, medium, narrow and wide
// again, light and dark, with the menu open.
test('HS2-7PSBHQ clears one CI run from the Live section context menu', async ({ page, browserName }) => {
  test.setTimeout(150_000);
  const fixture = await watchedCiFixture();
  const { server } = fixture;
  try {
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server);
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    await expect(live).toHaveAttribute('data-mode', 'compact', { timeout: 30_000 });
    const chips = live.locator('[data-live-chip="ci"]'),
      menu = page.locator('[data-context-menu="live-ci"]'),
      items = menu.getByRole('menuitem');
    await fixture.report(1, 'CI', 'in_progress', Date.now() - 5 * 60_000);
    await fixture.report(2, 'Platforms', 'in_progress', Date.now() - 5 * 60_000);
    await expect(chips).toHaveCount(2, { timeout: 30_000 });
    const platforms = chips.filter({ hasText: /^Platforms · / });

    // Right-click on one chip offers that run alone.
    await platforms.click({ button: 'right' });
    await expect(items).toHaveCount(1);
    // HS2-3AC8AS: the press leaves no text selected behind the menu (WebKit selected the chip's label).
    expect(await page.evaluate(() => document.getSelection()?.toString() ?? '')).toBe('');
    await expect(items.first()).toHaveText('Clear CI Status');
    await expect(items.first()).toHaveAttribute('data-ci-clear-workflow', 'Platforms');
    await expect(items.first().locator('[data-lucide="eraser"]')).toBeAttached();
    await page.keyboard.press('Escape');
    await expect(menu).toHaveCount(0);

    // The context-menu key on a focused CI chip offers that run, at the chip. The passive Live line has no
    // toggle (HS2-NJE8DW); a run with a page is a focusable link chip (HS2-AS98S9).
    const platformsAction = live.getByRole('link', { name: /: open the main Platforms run \(opens in new tab\)$/u });
    await platformsAction.focus();
    // HS2-VWB4KK: the app handles the key itself, so every engine opens the menu below the focused chip.
    for (const key of ['Shift+F10', 'ContextMenu']) {
      await page.keyboard.press(key);
      await expect(items, key).toHaveCount(1);
      await expect(items.first()).toHaveAttribute('data-ci-clear-workflow', 'Platforms');
      const [actionBox, menuBox] = await Promise.all([platformsAction.boundingBox(), items.first().boundingBox()]);
      expect(menuBox!.y, key).toBeGreaterThanOrEqual(actionBox!.y + actionBox!.height - 1);
      expect(Math.abs(menuBox!.x - actionBox!.x), key).toBeLessThanOrEqual(16);
      await page.screenshot({ path: `target/visual-captures/hs2-vwb4kk-${browserName}-${key.replace('+', '-')}.png` });
      await page.keyboard.press('Escape');
      await expect(menu).toHaveCount(0);
      await platformsAction.focus();
    }
    // A right-click after the keys still opens at the pointer.
    await platforms.click({ button: 'right' });
    await expect(items).toHaveCount(1);
    await expect(live).toHaveAttribute('data-mode', 'compact');
    expect(await page.evaluate(() => document.getSelection()?.toString() ?? '')).toBe('');

    const capture = async (name: string) => {
      // The menu fades in; capture it settled.
      if (await menu.count())
        await menu.evaluate((node) =>
          // A cancelled motion rejects `finished` (HS2-BJ4H04).
          Promise.all(
            node.getAnimations({ subtree: true }).map((animation) => animation.finished.catch(() => undefined)),
          ),
        );
      await page.screenshot({ path: `target/visual-captures/hs2-d3jj49-${browserName}-${name}.png` });
    };
    for (const width of [1280, 1024, 390, 1280]) {
      await page.keyboard.press('Escape');
      await expect(menu).toHaveCount(0);
      await showProjectSidebarAt(page, width);
      // Right-click on the section, not a chip: every shown run.
      await live.click({ button: 'right', position: { x: 4, y: 4 } });
      // In the section's order: the newest report first.
      await expect(items).toHaveText(['Clear main Platforms Status', 'Clear main CI Status']);
      for (const each of await items.all()) {
        const box = await each.boundingBox();
        expect((box?.x ?? -1) >= 0 && (box?.x ?? 0) + (box?.width ?? 0) <= width).toBe(true);
      }
      await capture(`menu-${width}`);
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await capture('menu-dark-1280');
    await page.emulateMedia({ colorScheme: 'light' });

    // Clear only Platforms: its chip goes, the CI chip stays, and the server keeps the CI run.
    await items.filter({ hasText: 'Platforms' }).click();
    await expect(menu).toHaveCount(0);
    await expect(chips).toHaveCount(1, { timeout: 30_000 });
    await expect(chips.first()).toHaveText(/^CI · \d+:\d\d$/u);
    const state = await server.request<{ stores: { ci_runs: { workflow: string }[] }[] }>('/live-state');
    expect(state.stores.map((store) => store.ci_runs.map((run) => run.workflow))).toEqual([['CI']]);
    // With one run left, the section's menu offers it unnamed; clearing it leaves no chip.
    await chips.first().click({ button: 'right' });
    await expect(items).toHaveText(['Clear CI Status']);
    await items.first().click();
    await expect(chips).toHaveCount(0, { timeout: 30_000 });
    // Nothing shown: right-click keeps the browser's own menu. The empty passive line has no size to click.
    await live.dispatchEvent('contextmenu', { bubbles: true, cancelable: true });
    await expect(menu).toHaveCount(0);
    await page.mouse.move(640, 880);
    await capture('cleared-1280');
  } finally {
    await fixture.stop(page);
  }
});

// HS2-CZ0NY7 (maintainer choice): a CI run without a page is a passive badge, so the Live line ends its passive
// runs with a "…" menu that lists Clear CI Status for each shown run. Keyboard only: Tab reaches it, Enter opens
// it, choosing an item clears that run and returns focus to the button. Captured wide, medium, narrow and wide
// again, in light and dark, closed and open.
test('HS2-CZ0NY7 clears a CI run without a page from the Live line "…" menu by keyboard @ci-webkit', async ({
  page,
  browserName,
}) => {
  test.setTimeout(150_000);
  const fixture = await watchedCiFixture();
  const { server } = fixture;
  try {
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server);
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    await expect(live).toHaveAttribute('data-mode', 'compact', { timeout: 30_000 });
    const chips = live.locator('[data-live-chip="ci"]'),
      trigger = live.getByRole('button', { name: 'Live Actions' }),
      menu = page.getByRole('menu', { name: 'Live Actions' }),
      items = menu.getByRole('menuitem');
    await expect(trigger).toHaveCount(0);
    // A linked running Platforms run, then a newer failed CI run that reports no page (a passive badge).
    await fixture.report(2, 'Platforms', 'in_progress', Date.now() - 5 * 60_000);
    const now = Date.now();
    await server.request(`/checkouts/${server.checkoutId}/ci-status`, 'POST', {
      status: 'failure',
      branch: 'main',
      sha: '1a2b3c4d5e6f'.padEnd(40, '0'),
      workflow: 'CI',
      started_at_ms: now - 10 * 60_000,
      finished_at_ms: now - 60_000,
    });
    await expect(chips).toHaveCount(2, { timeout: 30_000 });
    // HS2-H36QPS: the report's watch Job reaches the open Queue in every engine, whether the page's first
    // read ran before the report (Chromium here) or after it (WebKit), so both capture the same Queue.
    await expect(
      page.getByRole('listbox', { name: 'Jobs' }).locator('[data-job-title]', { hasText: 'Platforms on main for' }),
    ).toBeVisible({ timeout: 30_000 });
    const passive = chips.filter({ hasText: 'CI failed' });
    // The passive badge is no tab stop of its own.
    expect(
      await passive.evaluate((node) => node.matches('button, a, [tabindex]') || !!node.querySelector('button')),
    ).toBe(false);
    await expect(trigger).toBeVisible();
    await expect(trigger).toHaveAttribute('aria-haspopup', 'menu');
    await expect(trigger).toHaveAttribute('aria-expanded', 'false');

    const capture = async (name: string) => {
      await waitForSettledMotion(page);
      await page.screenshot({ path: `target/visual-captures/hs2-cz0ny7-${browserName}-${name}.png` });
    };
    // Start at the sidebar's first control and press Tab, as a keyboard user would, until `target` has focus.
    // WebKit on macOS moves between buttons with Option+Tab, as Safari does without Full Keyboard Access.
    const tab = browserName === 'webkit' ? 'Alt+Tab' : 'Tab';
    const tabTo = async (target: Locator) => {
      await sidebar.getByRole('button').first().focus();
      for (let press = 0; press < 40; press += 1) {
        if (await target.evaluate((node) => node === document.activeElement)) break;
        await page.keyboard.press(tab);
      }
      await expect(target).toBeFocused();
    };
    for (const width of [1280, 1024, 390, 1280]) {
      await showProjectSidebarAt(page, width);
      await expect(trigger).toBeVisible();
      // The button sits on the Live line after the passive CI badge, inside the sidebar.
      const [badgeBox, triggerBox, liveBox] = await Promise.all([
        passive.boundingBox(),
        trigger.boundingBox(),
        live.boundingBox(),
      ]);
      expect(triggerBox!.x + triggerBox!.width, `${width}`).toBeLessThanOrEqual(liveBox!.x + liveBox!.width + 1);
      expect(
        triggerBox!.y > badgeBox!.y + 1 || triggerBox!.x >= badgeBox!.x + badgeBox!.width - 1,
        `${width}: after the badge`,
      ).toBe(true);
      await page.mouse.move(width - 4, 880);
      await capture(`line-${width}`);
      // HS2-FVM9S7: the Queue's empty-state copy beside the running job row is whole and uncovered
      // while the menu is closed; only the open menu, a top-layer popover, overlaps it.
      const emptyCopy = page.getByText('Create a ticket to start planning this project.', { exact: true });
      const emptyCopyFit = async () =>
        emptyCopy.evaluate((node) => {
          const box = node.getBoundingClientRect(),
            hits = [box.left + 2, box.left + box.width / 2, box.right - 2].map((x) =>
              node.contains(document.elementFromPoint(x, box.top + box.height / 2)),
            );
          return { clipped: node.scrollWidth > node.clientWidth + 1, hits };
        });
      if (width >= 1024)
        expect(await emptyCopyFit(), `${width}: empty-state copy`).toEqual({
          clipped: false,
          hits: [true, true, true],
        });
      await trigger.focus();
      await page.keyboard.press('Enter');
      await expect(items).toHaveText(['Clear main CI Status', 'Clear main Platforms Status']);
      await expect(items.first()).toBeFocused();
      for (const each of await items.all()) {
        await expect(each.locator('[data-lucide="eraser"]')).toBeAttached();
        const box = await each.boundingBox();
        expect(box!.x >= 0 && box!.x + box!.width <= width, `${width}: menu inside the viewport`).toBe(true);
      }
      await capture(`menu-${width}`);
      if (width >= 1024) {
        const covered = await emptyCopyFit();
        expect(covered.clipped, `${width}: the open menu overlaps, never clips, the copy`).toBe(false);
      }
      await page.keyboard.press('Escape');
      await expect(menu).toBeHidden();
      await expect(trigger).toBeFocused();
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.mouse.move(1276, 880);
    await capture('line-dark-1280');
    await page.keyboard.press('Enter');
    await expect(items).toHaveCount(2);
    await capture('menu-dark-1280');
    await page.keyboard.press('Escape');
    await expect(menu).toBeHidden();
    await page.emulateMedia({ colorScheme: 'light' });

    // Keyboard only: Tab from the top of the sidebar reaches the "…" button.
    await tabTo(trigger);
    // Open it and choose the linked Platforms run: the menu closes and focus returns to the button.
    await page.keyboard.press('Enter');
    await expect(items.first()).toBeFocused();
    await page.keyboard.press('ArrowDown');
    await expect(items.nth(1)).toBeFocused();
    await expect(items.nth(1)).toHaveText('Clear main Platforms Status');
    await page.keyboard.press('Enter');
    await expect(menu).toBeHidden();
    await expect(trigger).toBeFocused();
    // Its chip goes; the passive CI badge and the button stay, and the server keeps the CI run. The pushed
    // re-render changes the closed menu's items, and the button keeps focus (KF-DR65MG, HS2-2VASPZ).
    await expect(chips).toHaveCount(1, { timeout: 30_000 });
    await expect(chips.first()).toHaveText('CI failed');
    await expect(trigger).toBeVisible();
    await expect(trigger).toBeFocused();
    const state = await server.request<{ stores: { ci_runs: { workflow: string }[] }[] }>('/live-state');
    expect(state.stores.map((store) => store.ci_runs.map((run) => run.workflow))).toEqual([['CI']]);
    // One run left: Tab back to the button; its unnamed item clears the passive run and the button leaves.
    await tabTo(trigger);
    await page.keyboard.press('Enter');
    await expect(items).toHaveText(['Clear CI Status']);
    await page.keyboard.press('Enter');
    await expect(menu).toBeHidden();
    await expect(chips).toHaveCount(0, { timeout: 30_000 });
    await expect(trigger).toHaveCount(0);
    await page.mouse.move(1276, 880);
    await capture('cleared-1280');
  } finally {
    await fixture.stop(page);
  }
});

// HS2-4R99XY: a cross-server (remote) project tab shows the same Live gauges and badges as a local one. The
// browser's `remote:<binding>:<checkout>` id never equals the remote server's checkout id, so the section reads
// the tab's own live store by the remote checkout id; a reported failing run still reaches its chip.
test('project sidebar Live section shows gauges and badges for a remote project tab (HS2-4R99XY)', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server, undefined, remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', server.checkoutId));
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    await expect(live).toHaveAttribute('data-mode', 'compact', { timeout: 30_000 });
    const resources = sidebar.locator('[data-host-resource-summary="compact"]');
    await expect(resources).toBeVisible();
    await expect(resources).toContainText('tok/min');
    await expect(live.locator('svg.glance-gauge')).toHaveCount(0);

    await server.request(`/checkouts/${server.checkoutId}/ci-status`, 'POST', {
      status: 'failure',
      branch: 'main',
      sha: '9f8e7d6c5b4a',
      workflow: 'CI',
      started_at_ms: Date.now() - 18 * 60_000,
      finished_at_ms: Date.now() - 12 * 60_000,
    });
    const chip = live.locator('[data-live-chip="ci"]');
    await expect(chip).toBeVisible({ timeout: 30_000 });
    await expect(chip).toHaveAttribute('data-tone', 'danger');
    for (const width of [1280, 1024, 1280]) {
      await page.setViewportSize({ width, height: 900 });
      await expect(chip).toBeVisible();
      await live.screenshot({ path: `target/visual-captures/hs2-4r99xy-remote-live-${width}.png` });
    }
  } finally {
    await server.stop(page);
  }
});

// HS2-0EQMZZ: a host callout keeps 16px (the 8px grid's next step) below the gauges and badges in both
// modes, wide to medium to wide while the sidebar shows (narrower widths make it a drawer), in the real app with the server's host health replaced
// by a synthetic critical-disk snapshot.
test('keeps a host callout under the Host Stats header line and above Resources (HS2-0EQMZZ, HS2-NJE8DW)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1280, height: 900 });
    const state = { ...demoLiveState('stalled'), store: server.store, checkouts: [server.checkoutId], claims: [] };
    await openProject(page, server, async () => {
      await page.route('**/host-health', (route) => route.fulfill({ json: demoHostHealth('disk-critical') }));
      await page.route('**/live-state', (route) =>
        route.fulfill({ json: { epoch_ms: state.epoch_ms, stores: [state] } }),
      );
    });
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    await expect(live.locator('[data-live-chip="state"]')).toBeVisible({ timeout: 30_000 });
    // The passive Live line keeps its chips but carries no callout and no toggle.
    await expect(live.locator('[data-host-callout]')).toHaveCount(0);
    await expect(live.getByRole('button', { name: /^Show live details/ })).toHaveCount(0);
    const hostStats = await openHostStats(sidebar);
    const callout = hostStats.locator('[data-host-header] [data-host-callout="disk"]');
    await expect(callout).toBeVisible({ timeout: 30_000 });
    await expect(callout).toHaveAttribute('role', 'alert');
    const layout = () =>
      hostStats.evaluate((root) => {
        const line = root
            .querySelector('[data-host-header] [data-component="list-inset-text"]')!
            .getBoundingClientRect(),
          banner = root.querySelector('[data-host-callout]')!.getBoundingClientRect(),
          resources = [...root.querySelectorAll('[data-component="list-header"]')]
            .find((header) => header.textContent.includes('Resources'))!
            .getBoundingClientRect(),
          page = root.getBoundingClientRect();
        return {
          lineGap: Math.round(banner.top - line.bottom),
          resourcesGap: Math.round(resources.top - banner.bottom),
          inside: banner.left >= page.left - 1 && banner.right <= page.right + 1,
        };
      });
    const gaps = new Set<string>();
    for (const width of [1440, 1120, 390, 1440]) {
      await showProjectSidebarAt(page, width);
      await expect(callout).toBeVisible();
      const measured = await layout();
      expect(measured.lineGap, `line gap at ${width}`).toBeGreaterThan(0);
      expect(measured.resourcesGap, `Resources gap at ${width}`).toBeGreaterThan(measured.lineGap);
      expect(measured.inside, `callout inside the page at ${width}`).toBe(true);
      gaps.add(`${measured.lineGap}/${measured.resourcesGap}`);
      await sidebar.screenshot({ path: `target/visual-captures/hs2-0eqmzz-host-stats-callout-${width}.png` });
    }
    // The spacing comes from the page's lists, so it is the same at every width.
    expect([...gaps]).toHaveLength(1);
    await page.emulateMedia({ colorScheme: 'dark' });
    await sidebar.screenshot({ path: 'target/visual-captures/hs2-0eqmzz-host-stats-callout-dark-1440.png' });
  } finally {
    await server.stop(page);
  }
});

// HS2-K4DY5G: a remote project's sidebar callouts describe the remote machine, never this one. The local
// tab's server reports a critical disk and the remote tab's server a battery warning; each tab's sidebar
// shows only its own server's warning, in both directions.
test('a remote project tab shows its own server host warnings, not the local machine (HS2-K4DY5G)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const remoteId = remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', server.checkoutId);
    const localPath = `/__hotsheet/project-api/${server.checkoutId}`;
    const remotePath = `/__hotsheet/project-api/${encodeURIComponent(remoteId)}`;
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.route(/\/__hotsheet\/folders\/choose$/, (route) =>
      route.fulfill({ json: { path: `${server.root}-remote` } }),
    );
    let opened = 0;
    await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) => {
      opened += 1;
      return route.fulfill({
        status: 201,
        json:
          opened === 1
            ? { id: server.checkoutId, root: server.root, name: 'Launch', stores: [server.store], apiPath: localPath }
            : { id: remoteId, root: remoteId, name: 'Build host · API', stores: [], apiPath: remotePath },
      });
    });
    // Both tabs reach the fixture server, as the bridge reaches a real remote one; only host health differs.
    for (const [prefix, scenario, hostName, availableGib] of [
      [localPath, 'disk-critical', 'Local studio', 16],
      [remotePath, 'battery', 'Build host', 8],
    ] as const) {
      const snapshot = demoHostHealth(scenario);
      snapshot.host.name = hostName;
      snapshot.sampled_at = new Date().toISOString();
      snapshot.valid_until_ms = Date.now() + 120_000;
      snapshot.signals.memory.available_bytes = availableGib * 1024 ** 3;
      snapshot.signals.memory.total_bytes = 32 * 1024 ** 3;
      await page.route(`**${prefix}/host-health`, (route) => route.fulfill({ json: snapshot }));
      await page.route(`**${prefix}/**`, async (route) => {
        const incoming = new URL(route.request().url());
        if (incoming.pathname.endsWith('/host-health')) return route.fallback();
        let path = incoming.pathname.slice(prefix.length);
        if (prefix === remotePath)
          path = path.replace(`/checkouts/${encodeURIComponent(remoteId)}`, `/checkouts/${server.checkoutId}`);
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
    }
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await expect(projectTab(page, 'Launch')).toBeVisible();
    await page.getByRole('button', { name: 'Add Project' }).click();
    await page.getByRole('button', { name: 'Local Project' }).click();
    await expect(projectTab(page, 'Build host · API')).toBeVisible({ timeout: 30_000 });

    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    const tabs = sidebar.getByRole('tablist', { name: 'Project sidebar pages' });
    const projectPageTab = tabs.getByRole('tab', { name: 'Page 1 of 2: Project' });
    const hostTab = tabs.getByRole('tab', { name: 'Page 2 of 2: Host Stats' });
    const hostStats = sidebar.locator('[data-host-stats-page]');
    // The remote tab is selected. Its Host Stats header names the remote server and shows that server's
    // battery warning, not this machine's disk warning (HS2-NJE8DW); the Project page's Live line has none.
    const header = hostStats.locator('[data-host-header]');
    await expect(sidebar.locator('[data-host-resource-summary="compact"]')).toBeVisible({ timeout: 30_000 });
    await expect(live.locator('[data-host-callout]')).toHaveCount(0);
    await hostTab.click();
    await expect(header).toHaveAttribute('data-host-header', 'remote');
    await expect(header.getByRole('heading', { name: 'Build host' })).toBeInViewport();
    await expect(header).toContainText('Remote server · updated just now');
    await expect(header.locator('[data-host-callout="power"]')).toBeVisible({ timeout: 30_000 });
    await expect(header.locator('[data-host-callout="disk"]')).toHaveCount(0);
    await expect(hostStats.getByRole('region', { name: 'RAM: 75%' })).toBeInViewport();
    for (const width of [1280, 1120, 1280]) {
      await page.setViewportSize({ width, height: 900 });
      await expect(header.locator('[data-host-callout="power"]')).toBeVisible({ timeout: 10_000 });
      await sidebar.screenshot({
        path: `target/visual-captures/hs2-k4dy5g-remote-warning-${width}.png`,
        timeout: 15_000,
      });
    }
    // The local tab keeps its own warning and none of the remote server's.
    await projectPageTab.click();
    await projectTab(page, 'Launch').click();
    await expect(live.locator('[data-host-callout]')).toHaveCount(0);
    await hostTab.click();
    await expect(header).toHaveAttribute('data-host-header', 'local', { timeout: 30_000 });
    await expect(header.getByRole('heading', { name: 'Local studio' })).toBeInViewport();
    await expect(header).toContainText('This computer · updated just now');
    await expect(header.locator('[data-host-callout="disk"]')).toBeVisible({ timeout: 30_000 });
    await expect(header.locator('[data-host-callout="power"]')).toHaveCount(0);
    await expect(hostStats.getByRole('region', { name: 'RAM: 50%' })).toBeInViewport();
    await expect(header.getByRole('heading', { name: 'Build host' })).toHaveCount(0);
  } finally {
    await server.stop(page);
  }
});

// The Workers choice names the live count and time since last progress (HS2-6B9S7P).
// With nobody working it keeps its plain name and hides the Kerf badge (HS2-FV0TC8).
test('Workers view choice names live workers and last progress (HS2-6B9S7P)', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server);
    const workers = page.locator('[data-segment-value="workers"]').first();
    const badge = workers.locator('[data-component="badge"][data-placement="corner"]');
    await expect(workers).toHaveAccessibleName('Workers View', { timeout: 30_000 });
    await expect(workers).toHaveAttribute('title', 'Workers view');
    await expect(badge).toHaveCount(0);

    const ticket = await server.request<{ id: string }>('/tickets', 'POST', {
      title: 'Claimed work',
      category: 'task',
    });
    await server.request(`/tickets/${ticket.id}/claim`, 'POST', { worker: 'worker-a', lease_minutes: 30 });
    await expect(workers).toHaveAccessibleName('Workers View, 1 live', { timeout: 30_000 });
    await expect(workers).toHaveAttribute('title', /^1 worker live · (last progress \S+ ago|no progress yet)$/);
    await expect(badge).toHaveText('1');
    await expect(badge).toHaveAttribute('data-tone', 'info');
    await expect(badge).toHaveAttribute('aria-hidden', 'true');

    await server.request(`/tickets/${ticket.id}/release`, 'POST', { worker: 'worker-a' });
    await expect(workers).toHaveAccessibleName('Workers View', { timeout: 30_000 });
    await expect(badge).toHaveCount(0);
  } finally {
    await server.stop(page);
  }
});

test('HS2-HWMW0D keeps the real Workers view and edit through worker updates and resize (HS2-T25VJF)', async ({
  page,
}) => {
  test.setTimeout(180_000);
  let fixtureCli = '';
  let fixtureEnv: NodeJS.ProcessEnv = {};
  const server = await realTicketServer({
    seed: async ({ root, env, cli }) => {
      fixtureCli = cli;
      fixtureEnv = env;
      const initialized = spawnSync('git', ['-C', root, 'init'], {
        env: withoutGitRepositoryEnv(env),
        encoding: 'utf8',
      });
      expect(initialized.status, initialized.stderr).toBe(0);
      const committed = spawnSync(
        'git',
        [
          '-C',
          root,
          '-c',
          'user.name=Hot Sheet fixture',
          '-c',
          'user.email=fixture@example.invalid',
          'commit',
          '--allow-empty',
          '-m',
          'Seed synthetic checkout',
        ],
        { env: withoutGitRepositoryEnv(env), encoding: 'utf8' },
      );
      expect(committed.status, committed.stderr).toBe(0);
    },
  });
  const run = (...args: string[]) => {
    const result = spawnSync(fixtureCli, ['-C', server.store, 'coordination', '--project', server.root, ...args], {
      cwd: server.root,
      env: fixtureEnv,
      encoding: 'utf8',
    });
    expect(result.status, `${args.join(' ')}: ${result.stderr}`).toBe(0);
  };
  try {
    const ticket = await server.request<{ id: string }>('/tickets', 'POST', {
      title:
        'Synthetic ticket with a long but readable name for the Workers view during a late worker update and a compact-layout resize',
      category: 'task',
    });
    const workerId = 'synthetic-worker-with-an-intentionally-long-label';
    await server.request(`/tickets/${ticket.id}/claim`, 'POST', { worker: workerId, lease_minutes: 30 });
    run('setup');
    run(
      'register',
      '--role',
      'worker',
      '--id',
      workerId,
      '--session',
      'worker-long-1',
      '--route',
      'human',
      '--lease-seconds',
      '3600',
    );
    for (let number = 1; number <= 7; number += 1)
      run(
        'register',
        '--role',
        'worker',
        '--id',
        `synthetic-worker-${number}`,
        '--session',
        `worker-${number}-1`,
        '--route',
        'human',
        '--lease-seconds',
        '3600',
      );
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1440, height: 844 });
    await openProject(page, server);
    await page.getByRole('button', { name: 'Workers' }).click();
    const columns = page.locator('.worker-columns');
    await expect(columns.locator('[data-worker-id]')).toHaveCount(8, { timeout: 30_000 });
    await expect(columns).toContainText(workerId);
    const ticketRow = columns.locator('[data-ticket-qualified-id]').first();
    await ticketRow.click();
    const inspector = page.getByRole('complementary', { name: 'Inspector rail' });
    await expect(inspector).toContainText('Synthetic ticket with a long but readable name');
    await page.getByRole('button', { name: 'Show Terminal Drawer' }).click();
    await expect(page.locator('[data-component="terminal-drawer"]')).toBeVisible();
    await inspector.getByRole('button', { name: 'Edit Ticket details' }).click();
    const editor = inspector.getByRole('textbox', { name: 'Ticket details' });
    const draft = 'Unsaved synthetic worker edit';
    const detailsWrites: unknown[] = [];
    page.on('request', (request) => {
      if (request.method() !== 'PATCH' || !new URL(request.url()).pathname.includes('/tickets/')) return;
      const payload: unknown = request.postDataJSON();
      if (payload && typeof payload === 'object' && 'details' in payload) detailsWrites.push(payload.details);
    });
    await editor.fill(draft);
    await expect(editor).toBeFocused();
    run(
      'register',
      '--role',
      'worker',
      '--id',
      'synthetic-worker-late',
      '--session',
      'worker-late-1',
      '--route',
      'human',
      '--lease-seconds',
      '3600',
    );
    await expect(columns.locator('[data-worker-id]')).toHaveCount(9, { timeout: 30_000 });
    await expect(editor).toHaveValue(draft);
    await expect(editor).toBeFocused();
    expect(detailsWrites).toEqual([]);
    const stack = page.locator('#app-compact-navigation');
    const compactReader = stack.locator(
      '[data-nav-key="reader:workspace-reader"][data-nav-active="true"]:not([data-nav-exiting]):not([data-nav-chrome-copy])',
    );
    const back = stack.locator('[data-nav-back]').first();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme, reducedMotion: 'reduce' });
      for (const [name, width] of [
        ['wide', 1440],
        ['medium', 900],
        ['phone', 390],
        ['returned-wide', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 844 });
        const compact = isMobileViewport(width);
        await expect(page.locator('section#app[data-compact-navigation-active="true"]')).toHaveCount(compact ? 1 : 0);
        await expect(columns.locator('[data-worker-id]')).toHaveCount(9);
        await page.evaluate(
          () =>
            new Promise<void>((resolve) => {
              requestAnimationFrame(() => {
                requestAnimationFrame(() => {
                  resolve();
                });
              });
            }),
        );
        if (compact) {
          await expect(inspector).toHaveCount(0);
          await ticketRow.click();
          await expect(compactReader).toBeVisible();
          await expect.poll(() => detailsWrites).toEqual([draft]);
        } else {
          const showInspector = page.getByRole('button', { name: 'Show Ticket Inspector' });
          if (await showInspector.isVisible()) await showInspector.click();
          await expect(page.getByRole('button', { name: 'Hide Ticket Inspector' })).toBeVisible();
        }
        const ticketSurface = compact ? compactReader : inspector;
        const detailsField = ticketSurface.getByRole('textbox', { name: 'Ticket details' });
        const detailsButton = ticketSurface.getByRole('button', { name: 'Edit Ticket details' });
        const details = detailsField.or(detailsButton);
        // Saving swaps the desktop textbox for the preview button. Read whichever one is present
        // in a single bounded step: counting first could leave inputValue() on a removed textbox
        // (HS2-3JPQZH, HS2-DE8BDH).
        await expect
          .poll(() =>
            details
              .evaluate((node) => (node instanceof HTMLTextAreaElement ? node.value : node.textContent), undefined, {
                timeout: 1_000,
              })
              .catch(() => ''),
          )
          .toContain(draft);
        await expect(ticketSurface.getByRole('combobox', { name: 'Category' })).toBeVisible();
        await expect(ticketSurface.getByRole('combobox', { name: 'Priority' })).toBeVisible();
        if (compact) {
          await details.scrollIntoViewIfNeeded();
          await expect(details).toBeInViewport();
        }
        await page.screenshot({
          path: test.info().outputPath(`hs2-hwmw0d-${scheme}-${name}.png`),
          animations: 'disabled',
        });
        if (compact) {
          await back.click();
          await expect(compactReader).toHaveCount(0);
          await expect(ticketRow).toBeVisible();
        }
      }
    }
    await expect
      .poll(async () => (await server.request<{ details: string }>(`/tickets/${ticket.id}`)).details)
      .toBe(draft);
    expect(detailsWrites).toEqual([draft]);
    // The same save can still be removing the textbox; never wait unbounded on it (HS2-3JPQZH).
    if (await editor.count()) await editor.blur({ timeout: 1_000 }).catch(() => undefined);
    await page.getByRole('button', { name: 'Hide Ticket Inspector' }).click();
    await page.getByRole('button', { name: 'Hide Terminal Drawer' }).click();
    const longWorker = columns.getByRole('region', { name: `${workerId} Worker Column` });
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme, reducedMotion: 'reduce' });
      for (const [name, width] of [
        ['wide', 1440],
        ['medium', 900],
        ['phone', 390],
        ['returned-wide', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 844 });
        await longWorker.scrollIntoViewIfNeeded();
        await expect(longWorker).toBeInViewport();
        await expect(longWorker).toContainText('Synthetic ticket with a long but readable name');
        await page.screenshot({
          path: test.info().outputPath(`hs2-hwmw0d-workers-${scheme}-${name}.png`),
          animations: 'disabled',
        });
      }
    }
  } finally {
    await page.goto('about:blank').catch(() => undefined);
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

test('HS2-HWMW0D shows a genuine zero-worker state in the real app', async ({ page }) => {
  test.setTimeout(120_000);
  let fixtureCli = '';
  let fixtureEnv: NodeJS.ProcessEnv = {};
  const server = await realTicketServer({
    seed: async ({ root, env, cli }) => {
      fixtureCli = cli;
      fixtureEnv = env;
      const initialized = spawnSync('git', ['-C', root, 'init'], {
        env: withoutGitRepositoryEnv(env),
        encoding: 'utf8',
      });
      expect(initialized.status, initialized.stderr).toBe(0);
      const committed = spawnSync(
        'git',
        [
          '-C',
          root,
          '-c',
          'user.name=Hot Sheet fixture',
          '-c',
          'user.email=fixture@example.invalid',
          'commit',
          '--allow-empty',
          '-m',
          'Seed synthetic checkout',
        ],
        { env: withoutGitRepositoryEnv(env), encoding: 'utf8' },
      );
      expect(committed.status, committed.stderr).toBe(0);
    },
  });
  try {
    const setup = spawnSync(fixtureCli, ['-C', server.store, 'coordination', '--project', server.root, 'setup'], {
      cwd: server.root,
      env: fixtureEnv,
      encoding: 'utf8',
    });
    expect(setup.status, setup.stderr).toBe(0);
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1440, height: 844 });
    await openProject(page, server);
    await page.getByRole('button', { name: 'Workers' }).click();
    const columns = page.locator('.worker-columns');
    await expect(columns.locator('[data-worker-id]')).toHaveCount(0, { timeout: 30_000 });
    await expect(columns.locator('.worker-columns__zero')).toContainText('No workers are registered');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme, reducedMotion: 'reduce' });
      for (const [name, width] of [
        ['wide', 1440],
        ['medium', 900],
        ['phone', 390],
        ['returned-wide', 1440],
      ] as const) {
        await page.setViewportSize({ width, height: 844 });
        await expect(columns.locator('.worker-columns__zero')).toContainText('No workers are registered');
        await page.screenshot({
          path: test.info().outputPath(`hs2-hwmw0d-zero-${scheme}-${name}.png`),
          animations: 'disabled',
        });
      }
    }
  } finally {
    await page.goto('about:blank').catch(() => undefined);
    await page.unrouteAll({ behavior: 'ignoreErrors' });
    await server.stop();
  }
});

// HS2-PPZQX9: a project whose one store stalled while another linked store progressed seconds ago used to
// read `Stalled · last progress <1m ago`. The state word now pairs with the progress of the stores that
// show it, in the chip title, the toggle's accessible name, and the expanded state row, while the Workers
// choice still names the project's freshest progress.
test('HS2-PPZQX9 pairs Stalled with the stalled store last progress, not a busier store', async ({ page }) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1280, height: 900 });
    const now = Date.now(),
      MINUTE = 60_000;
    const stalledDemo = demoLiveState('stalled'),
      busyDemo = demoLiveState('quiet');
    const stalled = {
      ...stalledDemo,
      store: 'ppzqx9-stalled',
      checkouts: [server.checkoutId],
      claims: [],
      workers: { live: 0, expected: 1 },
      activity: { ...stalledDemo.activity, active_since_ms: null, last_progress_ms: now - 34 * MINUTE },
    };
    const busy = {
      ...busyDemo,
      store: 'ppzqx9-busy',
      checkouts: [server.checkoutId],
      activity: { ...busyDemo.activity, active_since_ms: now - 10 * MINUTE, last_progress_ms: now - 20_000 },
      claims: busyDemo.claims.map((claim) => ({
        ...claim,
        claimed_at_ms: now - 10 * MINUTE,
        lease_expires_at_ms: now + 20 * MINUTE,
        eta_at_ms: null,
      })),
    };
    await openProject(page, server, () =>
      page.route('**/live-state', (route) => route.fulfill({ json: { epoch_ms: 1, stores: [stalled, busy] } })),
    );
    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const live = sidebar.locator('[data-component="project-live-section"]');
    await expect(live).toHaveAttribute('data-mode', 'compact', { timeout: 30_000 });
    const chip = live.locator('[data-live-chip="state"]');
    await expect(chip).toHaveAttribute('title', 'Stalled · last progress 34m ago', { timeout: 30_000 });
    await expect(chip).toHaveAttribute('data-tone', 'danger');
    // The passive Live line has no toggle or detail rows (HS2-NJE8DW); the chip's title carries the state.
    await expect(live.getByRole('button', { name: /^Show live details/ })).toHaveCount(0);
    // The Workers choice names the project's freshest progress, from the busy store.
    const workers = page.locator('[data-segment-value="workers"]').first();
    await expect(workers).toHaveAttribute('title', '2 workers live · last progress <1m ago');
    await page.mouse.move(640, 880);
    for (const width of [1280, 1024, 1280]) {
      await page.setViewportSize({ width, height: 900 });
      await expect(chip).toBeVisible();
      await live.screenshot({ path: `target/visual-captures/hs2-ppzqx9-stalled-chip-${width}.png` });
    }
    await expect(live.locator('[data-live-row]')).toHaveCount(0);
  } finally {
    await server.stop(page);
  }
});

test('the Live Needs-you chip searches for exactly the tickets waiting on you without toggling Live (HS2-15TCAN)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const create = async (title: string, status: string, waiting: boolean) => {
      const ticket = await server.request<{ id: string; slug: string }>('/tickets', 'POST', {
        title,
        category: 'task',
        ...(waiting ? { details: 'FEEDBACK NEEDED: Which approach should we take?' } : {}),
      });
      await server.request(`/tickets/${ticket.id}`, 'PATCH', { status });
      return ticket;
    };
    // Two Started tickets wait on you. A queued question, ongoing work, and an explicit review
    // request without a question are outside the chip's count.
    const waiting = [await create('First question', 'started', true), await create('Second question', 'started', true)];
    const queued = await create('Queued question', 'not_started', true);
    const running = await create('Running work', 'started', false);
    const reviewOnly = await create('Review-only work', 'started', false);
    const reviewed = await server.request<{ feedback_needed: boolean; needs_review: boolean }>(
      `/tickets/${reviewOnly.id}/assign`,
      'POST',
      { reviews: [{ who: 'reviewer@example.invalid', kind: 'review' }] },
    );
    expect(reviewed).toMatchObject({ feedback_needed: false, needs_review: true });
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server);
    const live = page
      .locator('section[aria-label="Project sidebar"]')
      .first()
      .locator('[data-component="project-live-section"]');
    const chip = live.getByRole('button', { name: 'Show tickets waiting on you (2)' });
    await expect(chip).toBeVisible({ timeout: 30_000 });
    // HS2-AS98S9: the hover hint is the action chip's own native title.
    await expect(chip).toHaveAttribute('title', 'Needs you · 2 tickets waiting on you');
    await expect(page.locator(`[data-ticket-slug="${reviewOnly.slug}"]`)).toBeVisible();
    await expect(live).toHaveAttribute('data-mode', 'compact');
    await page.screenshot({ path: test.info().outputPath('hs2-15tcan-live-chip-1280.png') });
    await chip.click();
    await expect(live).toHaveAttribute('data-mode', 'compact');
    await expect(page.getByRole('searchbox', { name: 'Search tickets' })).toContainText('is:waiting-on-you');
    await expect(
      page.locator('[data-search-field-id="workspace-search"] [data-component="search-field-token"]'),
    ).toHaveCount(1);
    for (const ticket of waiting) await expect(page.locator(`[data-ticket-slug="${ticket.slug}"]`)).toBeVisible();
    for (const ticket of [queued, running, reviewOnly])
      await expect(page.locator(`[data-ticket-slug="${ticket.slug}"]`)).toHaveCount(0);
    await expect(page.locator('[data-ticket-slug]')).toHaveCount(waiting.length);
    await page.screenshot({ path: test.info().outputPath('hs2-15tcan-waiting-results-1280.png') });
    for (const width of [1024, 390, 1280]) {
      await page.setViewportSize({ width, height: 900 });
      await expect(page.locator('[data-component="app-shell"]')).toHaveAttribute(
        'data-mobile',
        String(isMobileViewport(width)),
      );
      await expectProjectSidebarLayout(page, !isMobileViewport(width));
      await expect(page.locator('[data-ticket-slug]')).toHaveCount(waiting.length);
      for (const ticket of waiting) await expect(page.locator(`[data-ticket-slug="${ticket.slug}"]`)).toBeVisible();
      await page.screenshot({
        animations: 'disabled',
        path: test.info().outputPath(`hs2-15tcan-waiting-results-${width === 1280 ? '1280-restored' : width}.png`),
      });
    }
    // The rest of the passive line has no toggle (HS2-NJE8DW).
    await expect(live.getByRole('button', { name: /^Show live details/ })).toHaveCount(0);
    await expect(live).toHaveAttribute('data-mode', 'compact');
  } finally {
    await server.stop(page);
  }
});

test('a Live CI chip opens its run page (HS2-P46CQ5)', async ({ page }) => {
  test.setTimeout(120_000);
  const fixture = await watchedCiFixture();
  const { server } = fixture;
  try {
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server);
    // HS2-AS98S9: the chip is a native link opened in a new tab (the desktop shell sends the same
    // new-window request to the system browser, HS2-0A7FWS). The run page is stubbed, never fetched.
    await page
      .context()
      .route('https://github.com/**', (route) =>
        route.fulfill({ contentType: 'text/html', body: '<title>run</title>' }),
      );
    const opened: string[] = [];
    page.context().on('page', (popup) => {
      opened.push(popup.url());
      void popup.close();
    });
    const live = page
      .locator('section[aria-label="Project sidebar"]')
      .first()
      .locator('[data-component="project-live-section"]');
    await expect(live).toHaveAttribute('data-mode', 'compact', { timeout: 30_000 });
    await fixture.report(7, 'CI', 'in_progress', Date.now() - 65_000);
    const chip = live.getByRole('link', {
      name: /^CI · \d+:\d\d: open the main CI run \(opens in new tab\)$/u,
    });
    await expect(chip).toBeVisible({ timeout: 30_000 });
    await page.screenshot({ path: test.info().outputPath('hs2-p46cq5-ci-chip.png') });
    await expect(chip).toHaveAttribute('target', '_blank');
    await expect(chip).toHaveAttribute('rel', /noopener/u);
    await expect(chip).toHaveAttribute('title', /^main CI running for \d+:\d\d · /u);
    await chip.click();
    await expect.poll(() => opened).toEqual(['https://github.com/acme/widgets/actions/runs/7']);
    await expect(live).toHaveAttribute('data-mode', 'compact');
    // The keyboard reaches it too; the rest of the passive line has no toggle (HS2-NJE8DW).
    await chip.focus();
    await page.keyboard.press('Enter');
    await expect.poll(() => opened.length).toBe(2);
    await expect(live).toHaveAttribute('data-mode', 'compact');
    await expect(live.getByRole('button', { name: /^Show live details/ })).toHaveCount(0);
  } finally {
    await fixture.stop(page);
  }
});

test('HS2-MKCJZN leads the Host Stats Resources box with a full-width per-core meter', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const snapshot = demoHostHealth('normal');
    snapshot.sampled_at = new Date(now).toISOString();
    snapshot.valid_until_ms = now + 60_000;
    let cores: number[] = [];
    const frame = (seq: number, corePercent: number[]): HostCpuFrame => ({
      seq,
      status: 'live',
      busy_percent: 44,
      core_percent: corePercent,
      sampled_at: snapshot.sampled_at,
      interval_ms: 2_000,
    });
    await page.clock.setFixedTime(now);
    await page.routeWebSocket(/.*/, (route) => void route.close());
    const hostCpu = await mockHostChannel(page, hostSocketPath(server.checkoutId), {
      [HOST_CPU_TOPIC]: frame(1, cores),
    });
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(page, server, async () => {
      await page.route('**/host-health', (route) => route.fulfill({ json: snapshot }));
    });
    const sidebar = page.getByRole('region', { name: 'Project sidebar' }).first();
    const host = sidebar.locator('[data-host-resource-summary="page"]');
    const placed = async (label: string) => {
      const meter = host.locator('[data-component="cpu-core-meter"]');
      await expect(meter).toHaveAttribute('data-cores', String(cores.length));
      // HS2-WYHFF6: under load WebKit delivers the resize and the rail's slide after setViewportSize
      // returns, so a single read could land mid-reflow. Wait for the resting rail and motion, then
      // retry the read until the settled layout holds; the 1px limit is unchanged.
      await expectProjectSidebarLayout(page, true);
      await waitForSettledMotion(page);
      await expect(async () => {
        const geometry = await host.evaluate((root) => {
          const rect = (node: Element | null) => node!.getBoundingClientRect();
          const meter = rect(root.querySelector('[data-component="cpu-core-meter"]')),
            metrics = rect(root.querySelector('section.host-resource-summary__metric')!.parentElement),
            gauge = rect(root.querySelector('section[aria-label^="CPU:"]'));
          return { meter, metrics, gauge, overflow: root.scrollWidth - root.clientWidth };
        });
        // Above the CPU and GPU percentages, across the same full content width as the metrics.
        expect(geometry.meter.bottom, label).toBeLessThanOrEqual(geometry.gauge.top);
        expect(Math.abs(geometry.meter.left - geometry.metrics.left), label).toBeLessThanOrEqual(1);
        expect(Math.abs(geometry.meter.right - geometry.metrics.right), label).toBeLessThanOrEqual(1);
        expect(geometry.overflow, label).toBeLessThanOrEqual(1);
      }).toPass({ timeout: 10_000 });
    };
    for (const [index, count] of [8, 12, 32].entries()) {
      cores = Array.from({ length: count }, (_, coreIndex) => defined([0, 100, 35, 82][coreIndex % 4]));
      hostCpu.publish(HOST_CPU_TOPIC, frame(index + 2, cores));
      await page.reload();
      await sidebar.getByRole('tab', { name: 'Page 2 of 2: Host Stats' }).click();
      await expect(host).toBeVisible({ timeout: 30_000 });
      // The paged view slides Host Stats in; capture once it rests.
      await expect
        .poll(async () => {
          const before = (await host.boundingBox())?.x;
          await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(resolve)));
          return before === (await host.boundingBox())?.x;
        })
        .toBe(true);
      await placed(`${count} cores 1280`);
      await sidebar.screenshot({ path: testInfo.outputPath(`hs2-mkcjzn-${count}-cores-1280.png`) });
    }
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1280, 760, 390, 1280].entries()) {
        await showProjectSidebarAt(page, width);
        await placed(`32 cores ${scheme} ${width}`);
        await sidebar.screenshot({ path: testInfo.outputPath(`hs2-mkcjzn-32-${scheme}-${step}-${width}.png`) });
      }
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-5K3XFW the visible remote Host Stats sidebar follows its own host snapshots', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const remoteId = remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', server.checkoutId);
    const remotePath = `/__hotsheet/project-api/${encodeURIComponent(remoteId)}`;
    const read = hostHealthFixture('disks');
    read.host.name = 'Remote baseline host';
    read.sampled_at = new Date(now).toISOString();
    read.valid_until_ms = now + 60_000;
    const pushed = { ...read, host: { ...read.host, name: 'Remote live host' } };
    const resumed = { ...read, host: { ...read.host, name: 'Remote resumed host' } };
    await page.clock.setFixedTime(now);
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    const hostChannel = await mockHostChannel(page, hostSocketPath(remoteId), {}, [
      HOST_CPU_TOPIC,
      HOST_HARDWARE_TOPIC,
      HOST_HEALTH_SNAPSHOT_TOPIC,
    ]);
    let reads = 0;
    await page.setViewportSize({ width: 1440, height: 900 });
    await openProject(
      page,
      server,
      async () => {
        // The real remote bridge translates the browser-side id to the host's checkout id.
        const remoteCheckoutPath = `${remotePath}/checkouts/${encodeURIComponent(remoteId)}/`;
        await page.route(
          (url) => url.pathname.startsWith(remoteCheckoutPath),
          (route) => {
            const url = new URL(route.request().url());
            url.pathname = `${remotePath}/checkouts/${encodeURIComponent(server.checkoutId)}/${url.pathname.slice(remoteCheckoutPath.length)}`;
            return route.fallback({ url: url.href });
          },
        );
        await page.route(`**${remotePath}/host-health`, (route) => {
          reads++;
          return route.fulfill({ json: read });
        });
      },
      remoteId,
    );
    const sidebar = page.getByRole('region', { name: 'Project sidebar' }).first();
    const stats = await openHostStats(sidebar);
    const header = stats.locator('[data-host-header="remote"]');
    await expect(header.getByRole('heading', { name: read.host.name })).toBeVisible();
    await expect.poll(() => hostChannel.followers(HOST_HEALTH_SNAPSHOT_TOPIC)).toBe(1);
    const initialReads = reads;
    hostChannel.publish(HOST_HEALTH_SNAPSHOT_TOPIC, pushed);
    await expect(header.getByRole('heading', { name: pushed.host.name })).toBeVisible();
    expect(reads).toBe(initialReads);

    const visibility = (state: 'hidden' | 'visible') =>
      page.evaluate((value) => {
        Object.defineProperty(document, 'visibilityState', { value, configurable: true });
        document.dispatchEvent(new Event('visibilitychange'));
      }, state);
    await visibility('hidden');
    await expect.poll(() => hostChannel.followers(HOST_HEALTH_SNAPSHOT_TOPIC)).toBe(0);
    hostChannel.publish(HOST_HEALTH_SNAPSHOT_TOPIC, resumed);
    await expect(header.getByRole('heading', { name: pushed.host.name })).toBeVisible();
    await visibility('visible');
    await expect.poll(() => hostChannel.followers(HOST_HEALTH_SNAPSHOT_TOPIC)).toBe(1);
    await expect(header.getByRole('heading', { name: resumed.host.name })).toBeVisible();

    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1440, 900, 390, 1440].entries()) {
        await showProjectSidebarAt(page, width);
        await expect(header.getByRole('heading', { name: resumed.host.name })).toBeVisible();
        expect(await stats.evaluate((element) => element.scrollWidth - element.clientWidth)).toBeLessThanOrEqual(1);
        await waitForSettledMotion(page);
        await expect(page.getByText(/no checkout matches remote:/i)).toHaveCount(0);
        await sidebar.screenshot({ path: testInfo.outputPath(`remote-host-snapshot-${scheme}-${step}-${width}.png`) });
      }
    }
    expect(reads).toBe(initialReads);
  } finally {
    await server.stop(page);
  }
});

test('HS2-H6CKF2 Host Stats shows selected remote CPU cores or history and keeps the aggregate reading', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const remoteId = remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', server.checkoutId);
    const remotePath = `/__hotsheet/project-api/${encodeURIComponent(remoteId)}`;
    const snapshot = demoHostHealth('normal');
    snapshot.host.name = 'Remote build host';
    snapshot.sampled_at = new Date(now).toISOString();
    snapshot.valid_until_ms = now + 60_000;
    snapshot.signals.cpu.busy_percent = 18;
    snapshot.signals.memory.available_bytes = 16 * 1024 ** 3;
    snapshot.signals.memory.total_bytes = 32 * 1024 ** 3;
    snapshot.signals.cpu.history = {
      bucket_seconds: 300,
      ends_at: snapshot.sampled_at,
      average_percent: [20, 31, 18],
    };
    const cores = Array.from({ length: 8 }, () => [0, 100, 35, 41]).flat();

    await page.clock.setFixedTime(now);
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    const hostCpu = await mockHostChannel(page, hostSocketPath(remoteId), {
      [HOST_CPU_TOPIC]: {
        seq: 1,
        status: 'live',
        busy_percent: 44,
        core_percent: cores,
        sampled_at: snapshot.sampled_at,
        interval_ms: 2_000,
      },
    });
    await page.setViewportSize({ width: 1280, height: 900 });
    await openProject(
      page,
      server,
      async () => {
        await page.route(`**${remotePath}/host-health`, (route) => route.fulfill({ json: snapshot }));
      },
      remoteId,
    );
    await expect.poll(() => hostCpu.followers(HOST_CPU_TOPIC)).toBe(1);

    const sidebar = page.getByRole('region', { name: 'Project sidebar' }).first();
    const compact = sidebar.locator('[data-host-resource-summary="compact"]');
    const host = sidebar.locator('[data-host-resource-summary="page"]');
    const aggregateCpu = (scope: typeof host) => scope.getByRole('meter', { name: /^CPU utilization/ });
    const cpu = aggregateCpu(host);
    const memory = host.getByRole('region', { name: 'RAM: 50%' });
    const coreMeter = host.getByRole('img', { name: /^32 cores: core 1 0%, core 2 100%/ });
    const trend = host.getByRole('img', { name: 'Recent CPU usage, percent' });
    await expect(aggregateCpu(compact)).toHaveAttribute('aria-valuenow', '44');
    await expect(compact.getByRole('region', { name: 'RAM: 50%' })).toBeVisible();
    await expect(compact.locator('[data-component="cpu-core-meter"]')).toHaveCount(0);
    await expect(compact.getByRole('img', { name: 'Recent CPU usage, percent' })).toHaveCount(0);
    await compact.screenshot({ path: testInfo.outputPath('hs2-h6ckf2-compact.png') });

    await sidebar.getByRole('tab', { name: 'Page 2 of 2: Host Stats' }).click();
    await expect(host).toBeVisible();
    await expect(coreMeter).toBeVisible();
    await expect(trend).toHaveCount(0);
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1280, 760, 390, 1280].entries()) {
        await showProjectSidebarAt(page, width);
        await expect(coreMeter).toBeVisible();
        await expect(cpu).toHaveAttribute('aria-valuenow', '44');
        await expect(memory).toBeVisible();
        expect(await host.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
        await host.screenshot({ path: testInfo.outputPath(`hs2-h6ckf2-cores-${scheme}-${step}-${width}.png`) });
      }
    }

    hostCpu.publish(HOST_CPU_TOPIC, {
      seq: 2,
      status: 'unavailable',
      busy_percent: null,
      core_percent: [],
      sampled_at: null,
      interval_ms: 2_000,
    });
    await expect(coreMeter).toHaveCount(0);
    await expect(trend).toBeVisible();
    await expect(cpu).toHaveAttribute('aria-valuenow', '18');
    await host.screenshot({ path: testInfo.outputPath('hs2-h6ckf2-aggregate-fallback.png') });
    await sidebar.getByRole('tab', { name: 'Page 1 of 2: Project' }).click();
    await expect(compact.getByRole('img', { name: 'Recent CPU usage, percent' })).toHaveCount(0);
    await expect(aggregateCpu(compact)).toHaveAttribute('aria-valuenow', '18');
  } finally {
    await server.stop(page);
  }
});

test('HS2-TZBFQN HS2-YQBEC0 HS2-Y85WKB HS2-Z6M1W2 shows measured remote hardware totals and expanded device readings', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const remoteId = remoteProjectId('01M7S5JGSGWFWB3A2WHJ0P2NTC', server.checkoutId);
    const remotePath = `/__hotsheet/project-api/${encodeURIComponent(remoteId)}`;
    const snapshot = demoHostHealth('normal');
    snapshot.host.name = 'Remote hardware host';
    snapshot.sampled_at = new Date(now).toISOString();
    snapshot.valid_until_ms = now + 60_000;
    snapshot.signals.memory.available_bytes = 16 * 1024 ** 3;
    snapshot.signals.memory.total_bytes = 32 * 1024 ** 3;
    snapshot.disks = [...(hostGaugeDemoReadings.disks ?? [])];
    const ready = { ...demoHardwareFrame(now), seq: 2 };
    const readings = ready.readings;
    if (!readings) throw new Error('Hardware demo fixture has no ready readings');
    const degraded: HostHardwareFrame = {
      ...ready,
      seq: 3,
      readings: {
        disk: { status: 'unavailable', aggregate: null, devices: [] },
        network: { status: 'unsupported', aggregate: null, interfaces: [] },
        gpu: {
          status: 'ready',
          summary_percent: null,
          devices: [
            { id: 'gpu', name: 'GPU 1', percent: 0 },
            { id: 'gpu-two', name: 'GPU 2', percent: 64 },
          ],
        },
        memory_bandwidth: {
          status: 'unsupported',
          scope: null,
          read_bytes_per_second: null,
          write_bytes_per_second: null,
          total_bytes_per_second: null,
        },
      },
    };
    const starting: HostHardwareFrame = {
      seq: 1,
      status: 'starting',
      sampled_at: null,
      interval_ms: 2_000,
      readings: null,
    };

    await page.clock.setFixedTime(now);
    await page.routeWebSocket(/.*/, (route) => {
      void route.close();
    });
    const hardware = await mockHostChannel(page, hostSocketPath(remoteId), { [HOST_HARDWARE_TOPIC]: starting });
    await page.setViewportSize({ width: 1280, height: 900 });
    let hardwareHttpReads = 0;
    page.on('request', (request) => {
      if (new URL(request.url()).pathname === `${remotePath}/host-health/hardware`) hardwareHttpReads++;
    });
    await openProject(
      page,
      server,
      async () => {
        // The production remote bridge translates the browser's remote tab id before forwarding.
        const remoteCheckoutPath = `${remotePath}/checkouts/${encodeURIComponent(remoteId)}/`;
        await page.route(
          (url) => url.pathname.startsWith(remoteCheckoutPath),
          (route) => {
            const url = new URL(route.request().url());
            url.pathname = `${remotePath}/checkouts/${encodeURIComponent(server.checkoutId)}/${url.pathname.slice(remoteCheckoutPath.length)}`;
            return route.fallback({ url: url.href });
          },
        );
        await page.route(`**${remotePath}/host-health`, (route) => route.fulfill({ json: snapshot }));
      },
      remoteId,
    );
    await expect.poll(() => hardware.followers(HOST_HARDWARE_TOPIC)).toBe(1);

    const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
    const tabs = sidebar.getByRole('tablist', { name: 'Project sidebar pages' });
    const projectPage = tabs.getByRole('tab', { name: 'Page 1 of 2: Project' });
    const hostPage = tabs.getByRole('tab', { name: 'Page 2 of 2: Host Stats' });
    await expect(projectPage).toHaveAttribute('aria-selected', 'true');
    await hostPage.click();
    const host = sidebar.locator('[data-host-stats-page]');
    const resources = host.locator('[data-host-resource-summary="page"]');
    const disk = host.locator('[data-host-hardware="disk"]');
    const network = host.locator('[data-host-hardware="network"]');
    const gpu = host.locator('[data-host-hardware="gpu"]');
    const memoryBandwidth = host.locator('[data-host-hardware="memory"]');
    const captureStorage = async (name: string) => {
      await disk.scrollIntoViewIfNeeded();
      await expect(disk).toBeInViewport({ ratio: 0.9 });
      await disk.screenshot({ path: testInfo.outputPath(`sidebar-hardware-storage-${name}.png`) });
    };
    await expect(
      host.locator('[data-host-header="remote"]').getByRole('heading', { name: 'Remote hardware host' }),
    ).toBeInViewport();
    await expect(host.locator('[data-host-header="remote"]')).toContainText('Remote server · updated just now');
    await expect(disk).toHaveAttribute('data-reading-status', 'warming_up');
    await expect(disk).toContainText('Storage activity: Warming up');
    await expect(network).toHaveAttribute('data-reading-status', 'warming_up');
    // With no GPU device yet the Resources GPU gauge stands alone (HS2-Y4ZTZ3).
    await expect(gpu).toHaveCount(0);
    await expect(resources.getByRole('region', { name: 'GPU: Unavailable' })).toBeVisible();
    await expect(disk.getByText('900 GB free')).toBeVisible();
    await captureStorage('warming-up');

    hardware.publish(HOST_HARDWARE_TOPIC, ready);
    await expect(disk).toHaveAttribute('data-reading-status', 'ready');
    await expect(disk.getByText('External SSD', { exact: true })).toBeVisible();
    await expect(disk.getByText('2 MB/s', { exact: true })).toBeVisible();
    await expect(disk.getByText('0 MB/s', { exact: true })).toBeVisible();
    await expect(disk.getByText('42 ops/s', { exact: true })).toBeVisible();
    await expect(network.getByText('0.8 MB/s', { exact: true }).first()).toBeVisible();
    await expect(network.getByText('0.2 MB/s', { exact: true }).first()).toBeVisible();
    await expect(network.getByText('utun1', { exact: true })).toBeVisible();
    await expect(network.getByText('0.5 MB/s', { exact: true })).toBeVisible();
    // HS2-Z6M1W2: the measured total and the scoped read/write split follow Network.
    await expect(memoryBandwidth).toHaveAttribute('data-reading-status', 'ready');
    await expect(memoryBandwidth.getByRole('heading', { name: 'Memory Bandwidth' })).toBeVisible();
    await expect(memoryBandwidth.getByText('All memory controllers', { exact: true })).toBeVisible();
    for (const value of ['15.5 GB/s', '12.4 GB/s', '3.1 GB/s'])
      await expect(memoryBandwidth.getByText(value, { exact: true })).toBeVisible();
    await expect(resources.getByRole('region', { name: 'GPU: 0%' })).toBeVisible();
    // One GPU is the Resources gauge alone; the devices card would only repeat it (HS2-Y4ZTZ3).
    await expect(gpu).toHaveCount(0);
    const firstGpu = gpu.locator('[data-key="gpu"]');

    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1280, 760, 390, 1280].entries()) {
        await showProjectSidebarAt(page, width);
        await expect(disk).toBeVisible();
        await expect(network).toBeVisible();
        await expect(disk.getByText('42 ops/s', { exact: true })).toBeVisible();
        await expect(memoryBandwidth.getByText('15.5 GB/s', { exact: true })).toBeVisible();
        const [bytes, readOps, writeOps] = await disk.locator('.host-stats-page__readings').evaluate((grid) =>
          ['2 MB/s', '42 ops/s', '0 ops/s'].map((reading) => {
            // Each rate is a StableValue; measure its painted value, not the width template (HS2-KJH8H0).
            const cell = [...grid.querySelectorAll('.stable-value__value')].find(
              (item) => item.textContent.trim() === reading,
            )!;
            const text = document.createRange();
            text.selectNodeContents(cell);
            const { x, y, right } = text.getBoundingClientRect();
            return { x, y, right };
          }),
        );
        // Ops/s sits beside its rate, or under it once the card is too narrow (HS2-V16J2X).
        if (Math.abs(defined(bytes).y - defined(readOps).y) <= 1)
          expect(readOps?.x).toBeGreaterThan(defined(bytes).right);
        else expect(readOps?.y).toBeGreaterThan(defined(bytes).y);
        expect(Math.abs(defined(readOps).right - defined(writeOps).right)).toBeLessThanOrEqual(1);
        expect(await host.evaluate((node) => node.scrollWidth - node.clientWidth)).toBeLessThanOrEqual(1);
        await captureStorage(`${scheme}-${step}-${width}`);
        await memoryBandwidth.screenshot({
          path: testInfo.outputPath(`sidebar-memory-bandwidth-${scheme}-${step}-${width}.png`),
        });
      }
    }

    hardware.publish(HOST_HARDWARE_TOPIC, degraded);
    await expect(disk).toHaveAttribute('data-reading-status', 'unavailable');
    await expect(disk).toContainText('Storage activity: Unavailable');
    await expect(disk.getByText('900 GB free')).toBeVisible();
    await expect(disk.getByText('2 MB/s', { exact: true })).toHaveCount(0);
    await expect(network).toHaveAttribute('data-reading-status', 'unsupported');
    await expect(network).toContainText('Unsupported');
    await expect(network.getByText('No active interfaces')).toHaveCount(0);
    await expect(memoryBandwidth).toHaveAttribute('data-reading-status', 'unsupported');
    await expect(memoryBandwidth).toContainText('Unsupported');
    await expect(memoryBandwidth.getByText('15.5 GB/s', { exact: true })).toHaveCount(0);
    await memoryBandwidth.screenshot({ path: testInfo.outputPath('sidebar-memory-bandwidth-unsupported.png') });
    await expect(resources.getByRole('region', { name: 'GPU: Unavailable' })).toBeVisible();
    // HS2-5KN88Q: each device has its own dial in the cells grid; no "No host total" line.
    await expect(gpu.getByRole('region', { name: 'GPU 1: 0%' })).toBeVisible();
    await expect(firstGpu.getByText('0%', { exact: true })).toBeVisible();
    const secondGpu = gpu.locator('[data-key="gpu-two"]');
    await expect(secondGpu.getByText('GPU 2', { exact: true })).toBeVisible();
    await expect(secondGpu.getByText('64%', { exact: true })).toBeVisible();
    await captureStorage('degraded');
    await projectPage.click();
    await expect(projectPage).toHaveAttribute('aria-selected', 'true');
    await expect(
      sidebar.locator('[data-host-resource-summary="compact"]').getByRole('region', { name: 'GPU: Unavailable' }),
    ).toBeVisible();
    expect(hardwareHttpReads).toBe(0);
  } finally {
    await server.stop(page);
  }
});

test('HS2-M3BXRE aligns the four compact resource plots and value baselines', async ({ page }, testInfo) => {
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const health = demoHostHealth('normal');
    health.sampled_at = new Date(now).toISOString();
    health.valid_until_ms = now + 60_000;
    health.signals.cpu.busy_percent = 93;
    health.signals.memory.total_bytes = 32 * 1024 ** 3;
    health.signals.memory.available_bytes = 16 * 1024 ** 3;
    const minute = Math.floor(now / 60_000) * 60_000;
    const live = { ...demoLiveState('quiet'), store: server.store, checkouts: [server.checkoutId], claims: [] };
    live.rates.tokens = {
      window_minutes: 6,
      minutes: [1000, 100000, 5000, 42000, 8000, 140000].map((tokens, index) => ({
        start_ms: minute - (5 - index) * 60_000,
        tokens,
      })),
      peak_per_minute: 140000,
    };
    const frame = demoHardwareFrame(now);
    frame.readings!.gpu = {
      status: 'ready',
      summary_percent: 28,
      devices: [{ id: 'gpu', name: 'Synthetic GPU', percent: 28 }],
    };
    await page.clock.setFixedTime(now);
    await page.routeWebSocket(/.*/, (route) => void route.close());
    const hardware = await mockHostChannel(page, hostSocketPath(server.checkoutId), { [HOST_HARDWARE_TOPIC]: frame });
    await page.setViewportSize({ width: 1440, height: 900 });
    await openProject(page, server, async () => {
      await page.route('**/host-health', (route) => route.fulfill({ json: health }));
      await page.route('**/live-state', (route) =>
        route.fulfill({ json: { epoch_ms: live.epoch_ms, stores: [live] } }),
      );
    });
    const rail = page.locator('#app-left-rail');
    const card = rail.locator('[data-host-resource-summary="compact"]');
    const reading = (name: string) => card.getByRole('region', { name: new RegExp(`^${name}:`) });
    const check = async (label: string, originalHeight?: number) => {
      await expectProjectSidebarLayout(page, true);
      await waitForSettledMotion(page);
      await page.evaluate(async () => {
        await document.fonts.ready;
      });
      const metrics = await card.evaluate((root) =>
        Array.from(root.querySelectorAll('section[aria-label]')).map((metric) => {
          const [caption, plot, value] = Array.from(metric.children);
          const bounds = plot!.getBoundingClientRect();
          const valueRange = document.createRange();
          valueRange.selectNodeContents((value!.querySelector('[data-ai-rate-value]') ?? value)!);
          return {
            caption: caption!.getBoundingClientRect().top,
            plot: bounds.top,
            height: bounds.height,
            value: valueRange.getBoundingClientRect().top,
          };
        }),
      );
      expect(metrics).toHaveLength(4);
      const first = defined(metrics[0]);
      expect(first.height, label).toBeGreaterThan(0);
      expect(Math.abs(first.height - (originalHeight ?? first.height)), label).toBeLessThan(1);
      for (const metric of metrics.slice(1)) {
        expect(Math.abs(metric.caption - first.caption), label).toBeLessThan(1);
        expect(Math.abs(metric.plot - first.plot), label).toBeLessThan(1);
        expect(Math.abs(metric.height - first.height), label).toBeLessThan(1);
        expect(Math.abs(metric.value - first.value), label).toBeLessThan(1);
      }
      if (process.env.PROJECT_LIVE_VISUAL_CAPTURE) {
        await page.screenshot({ path: testInfo.outputPath(`${label}.png`) });
      }
      return first.height;
    };
    await expect(reading('CPU')).toHaveAccessibleName('CPU: 93%');
    await expect(reading('GPU')).toHaveAccessibleName('GPU: 28%');
    await expect(reading('RAM')).toHaveAccessibleName('RAM: 50%');
    await expect(reading('AI').locator('polyline')).toBeVisible();
    let height: number | undefined;
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of [1440, 1100, 390, 1440].entries()) {
        await showProjectSidebarAt(page, width);
        const measured = await check(`available-${scheme}-${step}-${width}`, height);
        height ??= measured;
      }
    }
    health.signals.cpu.busy_percent = null;
    delete health.signals.memory.available_bytes;
    frame.readings!.gpu = { status: 'unsupported', summary_percent: null, devices: [] };
    hardware.publish(HOST_HARDWARE_TOPIC, { ...frame, seq: 2 });
    await page.reload();
    await expect(reading('CPU')).toHaveAccessibleName('CPU: Unavailable');
    await expect(reading('GPU')).toHaveAccessibleName('GPU: Unavailable');
    await expect(reading('RAM')).toHaveAccessibleName('RAM: Unavailable');
    for (const [step, width] of [1440, 1100, 390, 1440].entries()) {
      await showProjectSidebarAt(page, width);
      await check(`unavailable-dark-${step}-${width}`, height);
    }
    const detailed = await openHostStats(rail);
    await expect(detailed.getByRole('heading', { name: 'Resources', exact: true })).toBeVisible();
    await expect(
      detailed.getByRole('region', { name: 'GPU: Unavailable', exact: true }).getByText('Unavailable'),
    ).toBeVisible();
  } finally {
    await server.stop(page);
  }
});
