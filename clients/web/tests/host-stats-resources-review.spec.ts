import { expect, type Locator, type Page, test } from '@playwright/test';

import { HOST_CPU_TOPIC, HOST_HARDWARE_TOPIC } from '../src/host-channel-feed';
import type { HostCpuFrame } from '../src/host-cpu-feed';
import type { HostHardwareFrame, HostNetworkKind } from '../src/host-hardware-feed';
import { formatByteRate } from '../src/host-hardware-readings';
import type { HostHealthSnapshot } from '../src/host-health';
import { projectScopedServerPath } from '../src/project-bridge';
import { defined } from '../src/test-defined';
import { demoHardwareFrame } from '../src/ux-demo/host-gauge-fixtures';
import { demoHostHealth } from '../src/ux-demo/live-section-fixtures';
import { mockHostChannel } from './host-channel-fixture';
import { openMockedProject } from './open-mocked-project';
import { setLeftRail, showProjectSidebarAt } from './project-sidebar-layout';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';

/**
 * The Host Stats page changes from the maintainer's Resources review (HS2-2DEZ8F), exercised in the real
 * app on an isolated server. Synthetic CPU and hardware frames share the host channel.
 */

type Server = Awaited<ReturnType<typeof realTicketServer>>;

const GIB = 1024 ** 3;
const WIDTHS = [1280, 760, 390, 1280] as const;

async function openHostStatsPage(
  page: Page,
  server: Server,
  { snapshot, hardware, cpu }: { snapshot: HostHealthSnapshot; hardware: HostHardwareFrame; cpu?: HostCpuFrame },
) {
  const apiPath = `/__hotsheet/project-api/${encodeURIComponent(server.checkoutId)}`;
  const socketPath = `/__hotsheet/project-api/${encodeURIComponent(server.checkoutId)}/rt/host/ws`;
  await page.routeWebSocket(/.*/, (route) => void route.close());
  // The tickets channel is piped to the real server, so the project's stream lifecycle (docs/40
  // §40.18) resyncs Host Stats without the legacy stream. A closed mock socket opens before it
  // closes, so the channel never fell back to its long poll (HS2-XJ0KD6). The host channel below
  // stays the spec's own.
  await routeProjectChangeSocket(page, server, server.checkoutId);
  const hostChannel = await mockHostChannel(page, socketPath, {
    [HOST_HARDWARE_TOPIC]: hardware,
    ...(cpu ? { [HOST_CPU_TOPIC]: cpu } : {}),
  });
  let hardwareSequence = hardware.seq;
  await page.route(/\/__hotsheet\/(?:remote\/)?projects\/open$/, (route) =>
    route.fulfill({
      status: 201,
      json: { id: server.checkoutId, root: server.root, name: 'live', stores: [server.store], apiPath },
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
      await route.fulfill({ response });
    } catch {
      await route.abort().catch(() => undefined);
    }
  });
  await page.route(/\/host-health(\?.*)?$/u, (route) => route.fulfill({ json: snapshot }));
  await page.goto('/');
  await openMockedProject(page);
  const sidebar = page.locator('section[aria-label="Project sidebar"]').first();
  const pager = sidebar.locator('#project-sidebar-pages');
  await pager.getByRole('tab', { name: 'Page 2 of 2: Host Stats' }).click();
  await expect(pager).toHaveAttribute('data-page', 'host-stats');
  const host = pager.locator('[data-host-stats-page]');
  await expect(host.locator('[data-host-resource-summary="page"]')).toBeVisible({ timeout: 30_000 });
  return {
    sidebar,
    host,
    hardwareFollowers: () => hostChannel.followers(HOST_HARDWARE_TOPIC),
    cpuFollowers: () => hostChannel.followers(HOST_CPU_TOPIC),
    hostConnections: hostChannel.connections,
    publish: (frame: Omit<HostHardwareFrame, 'seq'>) => {
      hostChannel.publish(HOST_HARDWARE_TOPIC, { ...frame, seq: ++hardwareSequence });
    },
  };
}

function hostSnapshot(now: number): HostHealthSnapshot {
  const snapshot = demoHostHealth('normal');
  snapshot.sampled_at = new Date(now).toISOString();
  snapshot.valid_until_ms = now + 10 * 60_000;
  snapshot.signals.memory.available_bytes = 11 * GIB;
  snapshot.signals.memory.total_bytes = 32 * GIB;
  return snapshot;
}

test('HS2-5K3XFW Host Stats follows hardware only while the project sidebar is visible', async ({ page }) => {
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const hardware = demoHardwareFrame(now);
    const legacyRequests: string[] = [];
    page.on('request', (request) => {
      if (new URL(request.url()).pathname.endsWith('/host-health/hardware')) legacyRequests.push(request.url());
    });
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { host, hardwareFollowers, cpuFollowers, hostConnections, publish } = await openHostStatsPage(page, server, {
      snapshot: hostSnapshot(now),
      hardware,
    });
    await expect.poll(hardwareFollowers).toBe(1);
    await expect.poll(cpuFollowers).toBe(1);
    expect(hostConnections()).toBe(1);
    const network = host.locator('[data-host-hardware="network"]');
    await expect(network.getByText('Wi-Fi (en0)', { exact: true })).toBeVisible();

    await setLeftRail(page, false);
    await expect.poll(() => [hardwareFollowers(), cpuFollowers(), hostConnections()]).toEqual([0, 0, 0]);
    const next = demoHardwareFrame(now);
    defined(next.readings!.network.interfaces[0]).name = 'Synthetic new interface';
    publish(next);

    await setLeftRail(page, true);
    await expect.poll(hardwareFollowers).toBe(1);
    await expect(network.getByText('Synthetic new interface', { exact: true })).toBeVisible();
    await expect(network.getByText('Wi-Fi (en0)', { exact: true })).toHaveCount(0);
    expect(legacyRequests).toHaveLength(0);
  } finally {
    await server.stop(page);
  }
});

/** Wait for the paged view's slide to rest so geometry and captures are stable. */
async function settled(page: Page, region: Locator) {
  await expect
    .poll(async () => {
      const before = (await region.boundingBox())?.x;
      await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(resolve)));
      return before === (await region.boundingBox())?.x;
    })
    .toBe(true);
}

/** Every painted text box stays inside the framed card and no two overlap (as HS2-7NM16H checks). */
async function expectTextsInside(card: Locator, label: string) {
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
}

test('HS2-V16J2X keeps Storage drive cards in bounds with the name on its own line and free space by the bar', async ({
  page,
}, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const snapshot = hostSnapshot(now);
    const drive = (id: string, label: string, free: number, total: number) => ({
      id,
      label,
      mount: `/synthetic/volumes/${id}`,
      store: false,
      manual: false,
      decision: 'included' as const,
      present: true,
      status: 'normal' as const,
      reason: null,
      free_bytes: free * GIB,
      total_bytes: total * GIB,
      consumption_bytes_per_hour: 0,
      hours_to_full: null,
    });
    // The reviewer's capture: an internal disk and an external one, plus a long synthetic name.
    snapshot.disks = [
      drive('disk-internal', 'Macintosh HD', 437, 926),
      drive('disk-external', 'ExtOwc', 2816, 3726),
      drive('disk-long', 'Synthetic Archive Volume With A Very Long Name', 120, 4000),
    ];
    const hardware = demoHardwareFrame(now);
    const rates = (read: number, write: number, readOps: number, writeOps: number) => ({
      read_bytes_per_second: read,
      write_bytes_per_second: write,
      read_operations_per_second: readOps,
      write_operations_per_second: writeOps,
    });
    hardware.readings!.disk.devices = [
      { id: 'disk-internal', name: 'disk3', rates: rates(7_200_000, 4_800_000, 170.2, 157.4) },
      { id: 'disk-external', name: 'disk5', rates: rates(228_500, 3_900_000, 42.8, 262.5) },
      { id: 'disk-long', name: 'disk7', rates: rates(999_900_000, 888_800_000, 99_999.9, 88_888.8) },
    ];
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { sidebar, host } = await openHostStatsPage(page, server, { snapshot, hardware });
    const cards = host.locator('[data-host-hardware="disk"] [aria-label$="storage statistics"]');
    await expect(cards).toHaveCount(3);
    await expect(cards.first().getByText('7.2 MB/s', { exact: true })).toBeVisible({ timeout: 30_000 });

    const check = async (label: string) => {
      for (const card of await cards.all()) {
        await expectTextsInside(card, label);
        const geometry = await card.evaluate((root) => {
          const rect = (selector: string) => root.querySelector(selector)!.getBoundingClientRect();
          const name = rect('[data-storage-name]'),
            track = rect('[data-component="progress-bar"] progress'),
            free = [...root.querySelectorAll('.host-stats-page__capacity [data-component="text"]')].at(-1)!;
          return { name, track, free: free.getBoundingClientRect(), overflow: root.scrollWidth - root.clientWidth };
        });
        // The name has its own line, above the bar; the free space is beside the bar, centered on it.
        expect(geometry.name.bottom, label).toBeLessThanOrEqual(geometry.track.top);
        expect(geometry.free.left, label).toBeGreaterThan(geometry.track.right);
        const center = (box: { top: number; bottom: number }) => (box.top + box.bottom) / 2;
        expect(Math.abs(center(geometry.free) - center(geometry.track)), label).toBeLessThanOrEqual(1.5);
        expect(geometry.overflow, label).toBeLessThanOrEqual(1);
        // Each ops/s reading ends at the same edge as the others in its card, beside or under its rate.
        const ends = await card
          .locator('.host-stats-page__operations')
          .evaluateAll((cells) => cells.map((cell) => Math.round(cell.getBoundingClientRect().right)));
        expect(new Set(ends).size, label).toBe(1);
      }
    };

    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of WIDTHS.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        await check(`${scheme} ${width}`);
        await host
          .locator('[data-host-hardware="disk"]')
          .screenshot({ path: testInfo.outputPath(`hs2-v16j2x-${scheme}-${step}-${width}.png`) });
      }
    }
    const separator = page.locator('#app-left-rail').getByRole('separator', { name: 'Resize Sidebar rail' });
    await separator.press('Home');
    await settled(page, host);
    await check('narrowest rail');
    await sidebar.screenshot({ path: testInfo.outputPath('hs2-v16j2x-narrowest-rail-dark.png') });
  } finally {
    await server.stop(page);
  }
});

test('HS2-1XG2G9 centers the Network I/O down/up totals on their own line', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const hardware = demoHardwareFrame(now);
    // The reviewer's capture: 106.1 kB/s down and 3.8 MB/s up, shown in MB/s only (HS2-NEJFE1).
    hardware.readings!.network.aggregate = { receive_bytes_per_second: 106_100, transmit_bytes_per_second: 3_800_000 };
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { host } = await openHostStatsPage(page, server, { snapshot: hostSnapshot(now), hardware });
    const card = host.locator('[aria-label="Active network interfaces"]');
    const totals = card.locator('[data-network-totals]');
    await expect(totals.getByText('0.1 MB/s', { exact: true })).toBeVisible({ timeout: 30_000 });
    const check = async (label: string) => {
      const geometry = await card.evaluate((root) => {
        const title = [...root.querySelectorAll('[data-component="text"]')].find(
          (node) => node.textContent.trim() === 'I/O',
        )!;
        const line = root.querySelector('[data-network-totals]')!;
        const parts = [...line.children].map((child) => child.getBoundingClientRect());
        const frame = root.getBoundingClientRect();
        return {
          title: title.getBoundingClientRect(),
          line: line.getBoundingClientRect(),
          left: Math.min(...parts.map((part) => part.left)),
          right: Math.max(...parts.map((part) => part.right)),
          frame: { left: frame.left, right: frame.right },
        };
      });
      // Its own line, below the title, centered in the card's content width.
      expect(geometry.line.top, label).toBeGreaterThanOrEqual(geometry.title.bottom);
      const lineCenter = (geometry.line.left + geometry.line.right) / 2,
        frameCenter = (geometry.frame.left + geometry.frame.right) / 2;
      expect(Math.abs((geometry.left + geometry.right) / 2 - lineCenter), label).toBeLessThanOrEqual(1);
      expect(Math.abs(lineCenter - frameCenter), label).toBeLessThanOrEqual(1);
      await expectTextsInside(card, label);
    };
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of WIDTHS.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        await check(`${scheme} ${width}`);
        await card.screenshot({ path: testInfo.outputPath(`hs2-1xg2g9-${scheme}-${step}-${width}.png`) });
      }
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-R2DEM4 sets the interfaces the Network I/O total leaves out apart from the counted ones', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const hardware = demoHardwareFrame(now);
    // The reviewer's capture: the total equals en0 because utun8 is a tunnel over it.
    hardware.readings!.network = {
      status: 'ready',
      aggregate: { receive_bytes_per_second: 106_100, transmit_bytes_per_second: 3_800_000 },
      interfaces: [
        {
          id: 'en0',
          name: 'en0',
          counted: true,
          rates: { receive_bytes_per_second: 106_100, transmit_bytes_per_second: 3_800_000 },
        },
        {
          id: 'utun8',
          name: 'utun8',
          counted: false,
          rates: { receive_bytes_per_second: 1_200, transmit_bytes_per_second: 972.3 },
        },
      ],
    };
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { host } = await openHostStatsPage(page, server, { snapshot: hostSnapshot(now), hardware });
    const card = host.locator('[aria-label="Active network interfaces"]');
    const counted = card.getByText('en0', { exact: true });
    const excluded = card.getByText('utun8', { exact: true });
    await expect(excluded).toBeVisible({ timeout: 30_000 });
    await expect(excluded).toHaveAttribute('data-network-counted', 'false');
    await expect(excluded).toHaveAttribute('title', 'utun8: not counted in the total');
    await expect(counted).toHaveAttribute('data-network-counted', 'true');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      const [countedColor, excludedColor, excludedRate] = await Promise.all(
        [counted, excluded, card.getByText('<0.1 MB/s', { exact: true }).first()].map((text) =>
          text.evaluate((node) => getComputedStyle(node).color),
        ),
      );
      expect(excludedColor, scheme).not.toBe(countedColor);
      expect(excludedRate, scheme).toBe(excludedColor);
      for (const [step, width] of WIDTHS.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        await expectTextsInside(card, `${scheme} ${width}`);
        await card.screenshot({ path: testInfo.outputPath(`hs2-r2dem4-${scheme}-${step}-${width}.png`) });
      }
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-R5W6CP shows a network-type icon before each Network I/O interface name', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const hardware = demoHardwareFrame(now);
    const link = (id: string, kind: HostNetworkKind, counted: boolean, receive: number) => ({
      id,
      name: id,
      kind,
      counted,
      rates: { receive_bytes_per_second: receive, transmit_bytes_per_second: receive / 2 },
    });
    hardware.readings!.network = {
      status: 'ready',
      aggregate: { receive_bytes_per_second: 300_000, transmit_bytes_per_second: 150_000 },
      interfaces: [
        link('en0', 'wifi', true, 106_100),
        link('en7', 'ethernet', true, 193_900),
        link('pdp_ip0', 'cellular', false, 2_000),
        link('utun8', 'vpn', false, 1_200),
        link('bridge100-synthetic-long-interface-name', 'virtual', false, 900),
        link('xyz0', 'other', false, 50),
      ],
    };
    const expected = [
      ['en0', 'wifi', 'Wi-Fi'],
      ['en7', 'ethernet-port', 'Ethernet'],
      ['pdp_ip0', 'signal', 'Cellular, not counted in the total'],
      ['utun8', 'shield', 'VPN, not counted in the total'],
      ['bridge100-synthetic-long-interface-name', 'box', 'Virtual, not counted in the total'],
      ['xyz0', 'network', 'Other network, not counted in the total'],
    ] as const;
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { host } = await openHostStatsPage(page, server, { snapshot: hostSnapshot(now), hardware });
    const card = host.locator('[aria-label="Active network interfaces"]');
    await expect(card.locator('[data-network-interface]')).toHaveCount(expected.length, { timeout: 30_000 });
    for (const [scheme, widths] of [
      ['light', WIDTHS],
      ['dark', [1280, 390]],
    ] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of widths.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        for (const [name, glyph, label] of expected) {
          const row = card.locator(`[data-network-interface="${name}"]`);
          const icon = row.getByRole('img', { name: label, exact: true });
          await expect(icon).toHaveAttribute('data-lucide', glyph);
          // The icon leads the name on the same line.
          const [iconBox, nameBox] = await Promise.all([
            icon.boundingBox(),
            row.locator('[data-network-counted]').boundingBox(),
          ]);
          expect(iconBox!.x + iconBox!.width, `${scheme} ${width} ${name}`).toBeLessThanOrEqual(nameBox!.x + 0.5);
          expect(Math.abs(iconBox!.y + iconBox!.height / 2 - (nameBox!.y + nameBox!.height / 2))).toBeLessThanOrEqual(
            1.5,
          );
        }
        await expectTextsInside(card, `${scheme} ${width}`);
        await card.screenshot({ path: testInfo.outputPath(`hs2-r5w6cp-${scheme}-${step}-${width}.png`) });
      }
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-Y4ZTZ3 shows the GPU devices card only while the live feed reports two or more GPUs', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const first = demoHardwareFrame(now);
    const withGpus = (percents: number[]) => {
      const frame = demoHardwareFrame(now);
      frame.readings!.gpu = {
        status: percents.length ? 'ready' : 'unavailable',
        summary_percent: percents.length === 1 ? (percents[0] ?? null) : null,
        devices: percents.map((percent, index) => ({ id: `gpu-${index}`, name: `GPU ${index + 1}`, percent })),
      };
      return frame;
    };
    first.readings!.gpu = withGpus([25]).readings!.gpu;
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { host, publish } = await openHostStatsPage(page, server, { snapshot: hostSnapshot(now), hardware: first });
    const resources = host.locator('[data-host-resource-summary="page"]');
    const devices = host.getByRole('region', { name: 'GPU device activity' });
    const expectGpus = async (percents: number[], label: string) => {
      const summary = percents.length === 1 ? `${percents[0]}%` : 'Unavailable';
      await expect(resources.getByRole('region', { name: `GPU: ${summary}` }), label).toBeVisible();
      if (percents.length > 1) {
        await expect(devices, label).toBeVisible();
        for (const [index, percent] of percents.entries()) {
          const row = devices.locator(`[data-key="gpu-${index}"]`);
          await expect(row.getByText(`GPU ${index + 1}`, { exact: true }), label).toBeVisible();
          await expect(row.getByText(`${percent}%`, { exact: true }), label).toBeVisible();
        }
      } else await expect(devices, label).toHaveCount(0);
      await host.screenshot({ path: testInfo.outputPath(`hs2-y4ztz3-${label}.png`) });
    };
    // 1 → 2 → 1 → 0 → 2 devices through live frames, as a GPU is attached, removed and lost.
    await expectGpus([25], '1-gpu');
    for (const [step, percents] of [[25, 70], [40], [], [10, 90]].entries()) {
      publish(withGpus(percents));
      await expectGpus(percents, `${step + 2}-${percents.length}-gpus`);
    }
    for (const [step, width] of WIDTHS.entries()) {
      await showProjectSidebarAt(page, width);
      await settled(page, host);
      await expectTextsInside(devices, String(width));
      await devices.screenshot({ path: testInfo.outputPath(`hs2-y4ztz3-two-gpus-${step}-${width}.png`) });
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-AYR4RY names GPUs by their model instead of "GPU 1"', async ({ page }, testInfo) => {
  test.setTimeout(120_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const single = demoHardwareFrame(now);
    single.readings!.gpu = {
      status: 'ready',
      summary_percent: 25,
      devices: [{ id: 'gpu-0', name: 'Apple M5 Pro', percent: 25 }],
    };
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { host, publish } = await openHostStatsPage(page, server, { snapshot: hostSnapshot(now), hardware: single });
    const resources = host.locator('[data-host-resource-summary="page"]');
    // One GPU: its gauge carries the model as hover text and in the meter's accessible name.
    const gauge = resources.getByRole('region', { name: 'GPU: 25%' });
    await expect(gauge).toHaveAttribute('title', 'Apple M5 Pro', { timeout: 30_000 });
    await expect(gauge.getByRole('meter', { name: 'Apple M5 Pro GPU utilization' })).toBeVisible();
    await resources.screenshot({ path: testInfo.outputPath('hs2-ayr4ry-single-gpu.png') });

    // Several GPUs list each model; a long one truncates with its full name as the title.
    const long = 'Synthetic Discrete Graphics Accelerator With An Extremely Long Model Name';
    const several = demoHardwareFrame(now);
    several.readings!.gpu = {
      status: 'ready',
      summary_percent: null,
      devices: [
        { id: 'gpu-0', name: 'Apple M5 Pro', percent: 25 },
        { id: 'gpu-1', name: long, percent: 70 },
        { id: 'gpu-2', name: 'GPU 3', percent: null },
      ],
    };
    publish(several);
    const devices = host.getByRole('region', { name: 'GPU device activity' });
    await expect(devices.getByText('Apple M5 Pro', { exact: true })).toBeVisible();
    await expect(devices.getByText(long, { exact: true })).toHaveAttribute('title', long);
    await expect(devices.getByText('GPU 3', { exact: true })).toBeVisible();
    await expect(resources.getByRole('region', { name: 'GPU: Unavailable' })).not.toHaveAttribute('title');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of WIDTHS.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        await expectTextsInside(devices, `${scheme} ${width}`);
        await devices.screenshot({ path: testInfo.outputPath(`hs2-ayr4ry-${scheme}-${step}-${width}.png`) });
      }
    }
  } finally {
    await server.stop(page);
  }
});

/** The Resources metric label (CPU, GPU, RAM, AI) whose section's accessible name starts with `metric`. */
function metricLabel(resources: Locator, metric: string) {
  return resources.locator(`section[aria-label^="${metric}:"] > [data-component="text"]`).first();
}

/** Each Resources label stays on one line inside the box. */
async function expectSingleLineLabels(resources: Locator, label: string) {
  const heights = await resources
    .locator(
      ':is(section.host-resource-summary__metric, section.host-resource-dial) > [data-component="text"]:first-child',
    )
    .evaluateAll((labels) => labels.map((node) => node.getBoundingClientRect().height));
  expect(Math.max(...heights) - Math.min(...heights), label).toBeLessThanOrEqual(0.5);
  await expectTextsInside(resources, label);
}

test('HS2-NX41K9 labels the Resources RAM metric with the total memory, "RAM (32 GB)"', async ({ page }, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const snapshot = hostSnapshot(now);
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { sidebar, host } = await openHostStatsPage(page, server, { snapshot, hardware: demoHardwareFrame(now) });
    const resources = host.locator('[data-host-resource-summary="page"]');
    await expect(metricLabel(resources, 'RAM')).toHaveText('RAM (32 GB)', { timeout: 30_000 });
    await expect(resources.getByRole('region', { name: 'RAM: 66%' })).toBeVisible();
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of WIDTHS.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        await expectSingleLineLabels(resources, `${scheme} ${width}`);
        await resources.screenshot({ path: testInfo.outputPath(`hs2-nx41k9-${scheme}-${step}-${width}.png`) });
      }
    }
    await page.locator('#app-left-rail').getByRole('separator', { name: 'Resize Sidebar rail' }).press('Home');
    await settled(page, host);
    await expectSingleLineLabels(resources, 'narrowest rail');
    await resources.screenshot({ path: testInfo.outputPath('hs2-nx41k9-narrowest-rail-dark.png') });
    // The Project page's compact quarter-width card keeps the short label.
    await sidebar.getByRole('tab', { name: 'Page 1 of 2: Project' }).click();
    const compact = sidebar.locator('[data-host-resource-summary="compact"]');
    await expect(metricLabel(compact, 'RAM')).toHaveText('RAM');
  } finally {
    await server.stop(page);
  }
});

test('HS2-D2TY03 labels the Resources CPU metric with the core count, "CPU (10 core)"', async ({ page }, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const snapshot = hostSnapshot(now);
    // The reviewer's ten per-core bars above the gauges.
    const cores = [12, 30, 88, 5, 41, 63, 9, 27, 54, 70];
    const cpu: HostCpuFrame = {
      seq: 1,
      status: 'live',
      sampled_at: new Date(now).toISOString(),
      busy_percent: 40,
      core_percent: cores,
      interval_ms: 2_000,
    };
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { sidebar, host } = await openHostStatsPage(page, server, {
      snapshot,
      hardware: demoHardwareFrame(now),
      cpu,
    });
    const resources = host.locator('[data-host-resource-summary="page"]');
    await expect(metricLabel(resources, 'CPU')).toHaveText('CPU (10 core)', { timeout: 30_000 });
    // The count matches the per-core meter it sits under.
    await expect(resources.locator('[data-component="cpu-core-meter"]')).toHaveAttribute('data-cores', '10');
    await expect(resources.getByRole('region', { name: 'CPU: 40%' })).toBeVisible();
    await expect(metricLabel(resources, 'RAM')).toHaveText('RAM (32 GB)');
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of WIDTHS.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        await expectSingleLineLabels(resources, `${scheme} ${width}`);
        await resources.screenshot({ path: testInfo.outputPath(`hs2-d2ty03-${scheme}-${step}-${width}.png`) });
      }
    }
    await page.locator('#app-left-rail').getByRole('separator', { name: 'Resize Sidebar rail' }).press('Home');
    await settled(page, host);
    await expectSingleLineLabels(resources, 'narrowest rail');
    await resources.screenshot({ path: testInfo.outputPath('hs2-d2ty03-narrowest-rail-dark.png') });
    await sidebar.getByRole('tab', { name: 'Page 1 of 2: Project' }).click();
    const compact = sidebar.locator('[data-host-resource-summary="compact"]');
    await expect(metricLabel(compact, 'CPU')).toHaveText('CPU');
  } finally {
    await server.stop(page);
  }
});

test('HS2-MS8V19 HS2-DZT1E2 draws per-core bars by tier: highest first, narrower lower tiers, OS tier names', async ({
  page,
}, testInfo) => {
  test.setTimeout(150_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    // HS2-DZT1E2: an M5 Pro-shaped chip in OS order, ten Performance (`M`, generic `standard`) cores on the low
    // logical ids, then five Super (`P`, generic `performance`) cores, with the OS's tier names.
    const cores = [6, 3, 72, 41, 18, 86, 54, 33, 9, 61, 95, 12, 44, 27, 70];
    const kinds = [...Array<'standard'>(10).fill('standard'), ...Array<'performance'>(5).fill('performance')] as const;
    const drawnKinds = [...kinds.slice(10), ...kinds.slice(0, 10)];
    const cpu: HostCpuFrame = {
      seq: 1,
      status: 'live',
      sampled_at: new Date(now).toISOString(),
      busy_percent: 40,
      core_percent: cores,
      core_kind: [...kinds],
      core_kind_names: { performance: 'Super', standard: 'Performance' },
      interval_ms: 2_000,
    };
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { host } = await openHostStatsPage(page, server, {
      snapshot: hostSnapshot(now),
      hardware: demoHardwareFrame(now),
      cpu,
    });
    const resources = host.locator('[data-host-resource-summary="page"]');
    const meter = resources.locator('[data-component="cpu-core-meter"]');
    await expect(meter).toHaveAttribute('data-core-kinds', 'true', { timeout: 30_000 });
    // The tier is in the accessible name and tooltip, by the OS's name and highest tier first, not only in the
    // drawing; the Super cores the OS numbers last come first.
    await expect(meter).toHaveAttribute(
      'aria-label',
      /^15 cores \(5 Super, 10 Performance\): core 1 \(Super\) 95%, core 2 \(Super\) 12%/u,
    );
    await expect(meter.locator('title')).toHaveText(/core 6 \(Performance\) 6%, core 7 \(Performance\) 3%/u);
    await expect(meter.locator('title')).not.toHaveText(/standard|efficiency/u);
    /** Each column's rendered left edge and width, from its bottom segment. */
    const columns = () =>
      meter.locator('rect').evaluateAll((rects) =>
        rects
          .filter((_, index) => index % 5 === 0)
          .map((rect) => {
            const box = rect.getBoundingClientRect();
            return { left: box.left, width: box.width, kind: rect.getAttribute('data-kind') };
          }),
      );
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of WIDTHS.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        // HS2-H6J9YA: crossing into the mobile drawer hides the sidebar, which stops and forgets its CPU feed;
        // reopening starts a new one after a paint, so the meter draws once that first frame answers.
        let drawn = await columns();
        await expect
          .poll(async () => (drawn = await columns()).map((column) => column.kind), { message: `${scheme} ${width}` })
          .toEqual(drawnKinds);
        const [s1, s2] = drawn;
        const lastSuper = defined(drawn[4]);
        const firstPerformance = defined(drawn[5]);
        // The second tier's columns are three quarters of the first tier's, and the tier gap is three ordinary gaps.
        expect(firstPerformance.width / defined(s1).width, `${scheme} ${width}`).toBeCloseTo(0.75, 1);
        const gap = defined(s2).left - (defined(s1).left + defined(s1).width);
        expect((firstPerformance.left - (lastSuper.left + lastSuper.width)) / gap, `${scheme} ${width}`).toBeCloseTo(
          3,
          1,
        );
        // The meter still spans the box (HS2-MKCJZN). Both rectangles come from one evaluation, so a
        // drawer still settling between two separate reads cannot straddle them (HS2-ZCVVM0).
        const { box, meterBox } = await resources.evaluate(
          (element, meterElement) => {
            const outer = element.getBoundingClientRect(),
              inner = (meterElement as Element).getBoundingClientRect();
            return { box: { x: outer.x, width: outer.width }, meterBox: { x: inner.x, width: inner.width } };
          },
          await meter.elementHandle(),
        );
        expect(meterBox.x, `${scheme} ${width}`).toBeGreaterThanOrEqual(box.x);
        expect(meterBox.x + meterBox.width, `${scheme} ${width}`).toBeLessThanOrEqual(box.x + box.width + 0.5);
        await resources.screenshot({ path: testInfo.outputPath(`hs2-dzt1e2-${scheme}-${step}-${width}.png`) });
      }
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-5KN88Q shows several GPUs as cells: a dial over a VRAM bar, two per row', async ({ page }, testInfo) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    type Device = NonNullable<HostHardwareFrame['readings']>['gpu']['devices'][number];
    const withDevices = (devices: Device[]) => {
      const frame = demoHardwareFrame(now);
      frame.readings!.gpu = { status: 'ready', summary_percent: null, devices };
      return frame;
    };
    const dedicated = (used: number, total: number) =>
      ({ state: 'dedicated', used_bytes: used * GIB, total_bytes: total * GIB }) as const;
    const shared = { state: 'shared', used_bytes: null, total_bytes: null } as const;
    const twins = withDevices([
      { id: 'gpu-0', name: 'NVIDIA GeForce RTX 4090', percent: 87, vram: dedicated(19, 24) },
      { id: 'gpu-1', name: 'NVIDIA GeForce RTX 4090', percent: 31, vram: dedicated(6, 24) },
    ]);
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { host, publish } = await openHostStatsPage(page, server, { snapshot: hostSnapshot(now), hardware: twins });
    const devices = host.getByRole('region', { name: 'GPU device activity' });
    const cell = (index: number) => devices.locator(`[data-key="gpu-${index}"]`);

    // Identical models: named once under the title, the cells numbered, each with its own VRAM bar.
    await expect(devices.getByText('2 × NVIDIA GeForce RTX 4090', { exact: true })).toBeVisible({ timeout: 30_000 });
    await expect(devices).toHaveAttribute('data-gpu-vram', 'true');
    await expect(cell(0).getByRole('region', { name: 'GPU 1: 87%' })).toHaveAttribute(
      'title',
      'NVIDIA GeForce RTX 4090',
    );
    await expect(cell(0).getByRole('meter', { name: 'NVIDIA GeForce RTX 4090 GPU 1 utilization' })).toBeVisible();
    await expect(cell(0).getByRole('progressbar', { name: 'GPU 1 VRAM used' })).toHaveAttribute(
      'aria-valuetext',
      '19 GB of 24 GB VRAM used',
    );
    await expect(cell(1).getByText('6 GB / 24 GB', { exact: true })).toBeVisible();
    /** Cells sit two to a row: the first two share a top edge and a third starts below them. */
    const expectTwoPerRow = async (count: number, label: string) => {
      const boxes = await devices.locator('[data-key^="gpu-"]').evaluateAll((cells) =>
        cells.map((node) => {
          const box = node.getBoundingClientRect();
          return { top: Math.round(box.top), left: Math.round(box.left), right: box.right };
        }),
      );
      expect(boxes, label).toHaveLength(count);
      expect(boxes[1]?.top, label).toBe(defined(boxes[0]).top);
      expect(boxes[1]?.left, label).toBeGreaterThan(defined(boxes[0]).right);
      if (count > 2) expect(boxes[2]?.top, label).toBeGreaterThan(defined(boxes[0]).top);
    };
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [step, width] of WIDTHS.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        await expectTwoPerRow(2, `${scheme} ${width}`);
        await expectTextsInside(devices, `${scheme} ${width}`);
        await devices.screenshot({ path: testInfo.outputPath(`hs2-5kn88q-twins-${scheme}-${step}-${width}.png`) });
      }
    }

    // Integrated + discrete: the shared GPU says so in words, with no empty bar.
    await page.emulateMedia({ colorScheme: 'light' });
    publish(
      withDevices([
        { id: 'gpu-0', name: 'Intel UHD Graphics 630', percent: 12, vram: shared },
        { id: 'gpu-1', name: 'AMD Radeon Pro 5500M', percent: 58, vram: dedicated(3, 8) },
        {
          id: 'gpu-2',
          name: 'GPU 3',
          percent: null,
          vram: { state: 'unsupported', used_bytes: null, total_bytes: null },
        },
      ]),
    );
    await expect(cell(0).getByText('VRAM: Shared', { exact: true })).toHaveAttribute(
      'title',
      'Shares system memory; no dedicated VRAM',
    );
    await expect(cell(0).getByRole('progressbar')).toHaveCount(0);
    await expect(cell(1).getByRole('progressbar', { name: 'AMD Radeon Pro 5500M VRAM used' })).toBeVisible();
    await expect(cell(2).getByText('VRAM: N/A', { exact: true })).toBeVisible();
    await expect(cell(2).getByRole('region', { name: 'GPU 3: Unavailable' })).toBeVisible();
    await expect(devices.getByText(/ × /u)).toHaveCount(0);
    for (const [step, width] of WIDTHS.entries()) {
      await showProjectSidebarAt(page, width);
      await settled(page, host);
      await expectTwoPerRow(3, `mixed ${width}`);
      await expectTextsInside(devices, `mixed ${width}`);
      await devices.screenshot({ path: testInfo.outputPath(`hs2-5kn88q-mixed-light-${step}-${width}.png`) });
    }

    // No dedicated VRAM anywhere: a plain grid of dials.
    publish(
      withDevices(
        [24, 71, 40, 3].map((percent, index) => ({
          id: `gpu-${index}`,
          name: 'Synthetic Pro W6800X',
          percent,
          vram: shared,
        })),
      ),
    );
    await expect(devices.getByText('4 × Synthetic Pro W6800X', { exact: true })).toBeVisible();
    await expect(devices).toHaveAttribute('data-gpu-vram', 'false');
    await expect(devices.getByText(/^VRAM/u)).toHaveCount(0);
    await expect(devices.getByRole('progressbar')).toHaveCount(0);
    await expect(cell(3).getByRole('region', { name: 'GPU 4: 3%' })).toBeVisible();
    await page.emulateMedia({ colorScheme: 'dark' });
    for (const [step, width] of WIDTHS.entries()) {
      await showProjectSidebarAt(page, width);
      await settled(page, host);
      await expectTwoPerRow(4, `dials ${width}`);
      await expectTextsInside(devices, `dials ${width}`);
      await devices.screenshot({ path: testInfo.outputPath(`hs2-5kn88q-dials-dark-${step}-${width}.png`) });
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-KJH8H0 holds the Storage and Network I/O numeric columns still while their values change', async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    const snapshot = hostSnapshot(now);
    snapshot.disks = [
      {
        id: 'disk-internal',
        label: 'Macintosh HD',
        mount: '/synthetic/volumes/internal',
        store: false,
        manual: false,
        decision: 'included',
        present: true,
        status: 'normal',
        reason: null,
        free_bytes: 45 * GIB,
        total_bytes: 460 * GIB,
        consumption_bytes_per_hour: 0,
        hours_to_full: null,
      },
    ];
    // The reviewer's capture (1 MB/s over 36.1 MB/s, `<0.1 MB/s` interface rates), then frames whose values
    // change length in every column.
    const steps = [
      { read: 1_000_000, write: 36_100_000, readOps: 55.3, writeOps: 59.8, down: 20_000, up: 30_000 },
      { read: 123_400_000, write: 40_000, readOps: 9, writeOps: 0, down: 888_800_000, up: 5_400_000 },
      { read: 0, write: 7_200_000, readOps: 888.8, writeOps: 170.2, down: 1_200_000, up: 0 },
    ];
    const frame = (step: (typeof steps)[number]) => {
      const hardware = demoHardwareFrame(now);
      const disk = {
        read_bytes_per_second: step.read,
        write_bytes_per_second: step.write,
        read_operations_per_second: step.readOps,
        write_operations_per_second: step.writeOps,
      };
      hardware.readings!.disk = {
        status: 'ready',
        aggregate: disk,
        devices: [{ id: 'disk-internal', name: 'disk3', rates: disk }],
      };
      const link = { receive_bytes_per_second: step.down, transmit_bytes_per_second: step.up };
      hardware.readings!.network = {
        status: 'ready',
        aggregate: link,
        interfaces: [{ id: 'en0', name: 'en0', kind: 'ethernet', counted: true, rates: link }],
      };
      return hardware;
    };
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { host, publish } = await openHostStatsPage(page, server, { snapshot, hardware: frame(defined(steps[0])) });
    const storage = host.locator('[aria-label="Macintosh HD storage statistics"]');
    const network = host.locator('[aria-label="Active network interfaces"]');
    await expect(storage.getByText('36.1 MB/s', { exact: true })).toBeVisible({ timeout: 30_000 });

    /** Each numeric slot's left and right edge from its card's left edge, in reading order. The paged view
     * can rest a subpixel off between frames; only movement inside the card is a column shift. */
    const slots = (card: Locator) =>
      card.evaluate((root) => {
        const origin = root.getBoundingClientRect().left;
        return [...root.querySelectorAll('.stable-value')].map((node) => {
          const box = node.getBoundingClientRect();
          return [Math.round((box.left - origin) * 2) / 2, Math.round((box.right - origin) * 2) / 2];
        });
      });
    let current = 0;
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [index, width] of WIDTHS.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        const label = `${scheme} ${width}`;
        const before = { storage: await slots(storage), network: await slots(network) };
        expect(before.storage, label).toHaveLength(4);
        // The down/up totals (HS2-Y824Y2), then the interface row's Down and Up.
        expect(before.network, label).toHaveLength(4);
        for (let turn = 0; turn < steps.length; turn++) {
          current = (current + 1) % steps.length;
          const step = defined(steps[current]);
          publish(frame(step));
          const values = storage.locator('.stable-value__value');
          await expect(values.first()).toHaveText(formatByteRate(step.read));
          await expect(network.locator('.stable-value__value').first()).toHaveText(formatByteRate(step.down));
          // Every slot keeps its edges whatever the value: nothing in either card moves.
          expect(await slots(storage), `${label} step ${current}`).toEqual(before.storage);
          expect(await slots(network), `${label} step ${current}`).toEqual(before.network);
          await expectTextsInside(storage, `${label} step ${current}`);
          await expectTextsInside(network, `${label} step ${current}`);
          await storage.screenshot({
            path: testInfo.outputPath(`hs2-kjh8h0-${scheme}-${index}-${width}-storage-step${current}.png`),
          });
        }
        await network.screenshot({ path: testInfo.outputPath(`hs2-kjh8h0-${scheme}-${index}-${width}-network.png`) });
      }
    }
  } finally {
    await server.stop(page);
  }
});

/** Painted text extents of the Network I/O interface table: its headers and each row's Down and Up values. */
async function networkColumns(card: Locator) {
  return card.evaluate(async (root) => {
    await document.fonts.ready;
    const painted = (node: Element) => {
      const range = document.createRange();
      range.selectNodeContents(node);
      const box = range.getBoundingClientRect();
      return { left: box.left, right: box.right, text: node.textContent.trim() };
    };
    const grid = root.querySelector('.host-stats-page__network-grid')!;
    const cells = [...grid.children];
    const headers = cells.slice(0, 3).map(painted);
    const rows = [];
    for (let index = 3; index + 2 < cells.length; index += 3)
      rows.push({
        down: painted(cells[index + 1]!.querySelector('.stable-value__value')!),
        up: painted(cells[index + 2]!.querySelector('.stable-value__value')!),
        downSlot: cells[index + 1]!.getBoundingClientRect().right,
        upSlot: cells[index + 2]!.getBoundingClientRect().right,
      });
    return { headers, rows, gap: Number.parseFloat(getComputedStyle(grid).columnGap) };
  });
}

test('HS2-NKXKVY always keeps a visible gap between the Network I/O Down and Up values', async ({ page }, testInfo) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    // The reviewer's capture (`<0.1 MB/s` in both columns of en0), then mixes where each column's value is
    // short, long or at the max-value template, on interfaces with short and long names.
    const steps = [
      { down: 20_000, up: 30_000 },
      { down: 888_800_000, up: 888_800_000 },
      { down: 20_000, up: 888_800_000 },
      { down: 888_800_000, up: 0 },
      { down: 1_200_000_000, up: 4_000 },
    ];
    const frame = (step: (typeof steps)[number]) => {
      const hardware = demoHardwareFrame(now);
      const link = { receive_bytes_per_second: step.down, transmit_bytes_per_second: step.up };
      hardware.readings!.network = {
        status: 'ready',
        aggregate: link,
        interfaces: [
          { id: 'en0', name: 'en0', kind: 'ethernet', counted: true, rates: link },
          {
            id: 'bridge100',
            name: 'bridge100-synthetic-long-name',
            kind: 'virtual',
            counted: true,
            rates: { receive_bytes_per_second: step.up, transmit_bytes_per_second: step.down },
          },
        ],
      };
      return hardware;
    };
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { host, publish } = await openHostStatsPage(page, server, {
      snapshot: hostSnapshot(now),
      hardware: frame(defined(steps[0])),
    });
    const card = host.locator('[aria-label="Active network interfaces"]');
    const firstValue = card.locator('.host-stats-page__network-grid .stable-value__value').first();
    await expect(firstValue).toHaveText('<0.1 MB/s', { timeout: 30_000 });
    let current = 0;
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [index, width] of WIDTHS.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        for (let turn = 0; turn < steps.length; turn++) {
          const label = `${scheme} ${width} step ${current}`;
          await expect(firstValue).toHaveText(formatByteRate(defined(steps[current]).down));
          const { headers, rows, gap } = await networkColumns(card);
          expect(gap, label).toBeGreaterThan(0);
          expect(rows, label).toHaveLength(2);
          for (const row of rows) {
            // The painted Down value ends at least one column gap before the painted Up value starts.
            expect(row.up.left - row.down.right, `${label} ${row.down.text}|${row.up.text}`).toBeGreaterThanOrEqual(
              gap - 0.5,
            );
            // Each value stays inside its own column, end-aligned under its header.
            expect(row.down.right, label).toBeLessThanOrEqual(row.downSlot + 0.5);
            expect(row.up.right, label).toBeLessThanOrEqual(row.upSlot + 0.5);
            expect(Math.abs(row.down.right - defined(headers[1]).right), `${label} Down`).toBeLessThanOrEqual(1);
            expect(Math.abs(row.up.right - defined(headers[2]).right), `${label} Up`).toBeLessThanOrEqual(1);
          }
          await expectTextsInside(card, label);
          if (current === 0)
            await card.screenshot({ path: testInfo.outputPath(`hs2-nkxkvy-${scheme}-${index}-${width}.png`) });
          current = (current + 1) % steps.length;
          publish(frame(defined(steps[current])));
        }
      }
    }
  } finally {
    await server.stop(page);
  }
});

test('HS2-Y824Y2 holds the Network I/O totals and their arrows still, each value left-aligned by its arrow', async ({
  page,
}, testInfo) => {
  test.setTimeout(180_000);
  const server = await realTicketServer();
  try {
    const now = Date.now();
    // The reviewer's capture (`<0.1 MB/s` both ways), then totals that change length in each direction.
    const steps = [
      { down: 20_000, up: 30_000 },
      { down: 888_800_000, up: 1_200_000_000 },
      { down: 0, up: 888_800_000 },
      { down: 1_200_000_000, up: 4_000 },
    ];
    const frame = (step: (typeof steps)[number]) => {
      const hardware = demoHardwareFrame(now);
      hardware.readings!.network.aggregate = {
        receive_bytes_per_second: step.down,
        transmit_bytes_per_second: step.up,
      };
      return hardware;
    };
    await page.clock.setFixedTime(now);
    await page.setViewportSize({ width: WIDTHS[0], height: 900 });
    const { host, publish } = await openHostStatsPage(page, server, {
      snapshot: hostSnapshot(now),
      hardware: frame(defined(steps[0])),
    });
    const card = host.locator('[aria-label="Active network interfaces"]');
    const totals = card.locator('[data-network-totals] .stable-value__value');
    await expect(totals.first()).toHaveText('<0.1 MB/s', { timeout: 30_000 });

    /** Each arrow's and each total slot's edges from the card's left edge, plus each value's painted left
     * edge, which must sit at its slot's left edge. */
    const geometry = () =>
      card.evaluate(async (root) => {
        await document.fonts.ready;
        const origin = root.getBoundingClientRect().left;
        const at = (value: number) => Math.round((value - origin) * 2) / 2;
        const line = root.querySelector('[data-network-totals]')!;
        const arrows = [...line.querySelectorAll('[data-lucide]')].map((node) => {
          const box = node.getBoundingClientRect();
          return [at(box.left), at(box.right)];
        });
        const slots = [...line.querySelectorAll('.stable-value')].map((node) => {
          const box = node.getBoundingClientRect();
          const range = document.createRange();
          range.selectNodeContents(node.querySelector('.stable-value__value')!);
          return { edges: [at(box.left), at(box.right)], textLeft: range.getBoundingClientRect().left - box.left };
        });
        return { arrows, slots };
      });
    let current = 0;
    for (const scheme of ['light', 'dark'] as const) {
      await page.emulateMedia({ colorScheme: scheme });
      for (const [index, width] of WIDTHS.entries()) {
        await showProjectSidebarAt(page, width);
        await settled(page, host);
        const before = await geometry();
        const label = `${scheme} ${width}`;
        expect(before.arrows, label).toHaveLength(2);
        expect(before.slots, label).toHaveLength(2);
        // Each total starts right after its own arrow.
        for (const [slot, { edges }] of before.slots.entries())
          expect(edges[0], `${label} slot ${slot}`).toBeGreaterThan(defined(defined(before.arrows[slot])[1]));
        for (let turn = 0; turn < steps.length; turn++) {
          current = (current + 1) % steps.length;
          const step = defined(steps[current]);
          publish(frame(step));
          await expect(totals.first()).toHaveText(formatByteRate(step.down));
          await expect(totals.last()).toHaveText(formatByteRate(step.up));
          const after = await geometry();
          const at = `${label} step ${current}`;
          // Neither arrow nor either slot moves, whatever the values' lengths.
          expect(after.arrows, at).toEqual(before.arrows);
          expect(
            after.slots.map((slot) => slot.edges),
            at,
          ).toEqual(before.slots.map((slot) => slot.edges));
          // Each value's text is left-aligned in its slot, beside its arrow.
          for (const slot of after.slots) expect(Math.abs(slot.textLeft), at).toBeLessThanOrEqual(0.5);
          await expectTextsInside(card, at);
          if (current === 0)
            await card.screenshot({ path: testInfo.outputPath(`hs2-y824y2-${scheme}-${index}-${width}.png`) });
        }
      }
    }
  } finally {
    await server.stop(page);
  }
});
