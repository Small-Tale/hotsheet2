import { expect, type Page, test } from '@playwright/test';

import type { LiveStoreState } from '../src/api';
import { HOST_CPU_TOPIC } from '../src/host-channel-feed';
import type { HostCpuFrame } from '../src/host-cpu-feed';
import { defined } from '../src/test-defined';
import { hostHealthFixture } from '../src/ux-demo/host-health-fixtures';
import { appRequests } from './app-requests';
import { mockHostChannel } from './host-channel-fixture';
import { mockProjectChannels } from './project-channels-fixture';
import { showProjectSidebarAt } from './project-sidebar-layout';
import { ticketsJson } from './ticket-page-fixture';

test.use({ deviceScaleFactor: 2 });

const capabilities = {
  create: true,
  update: true,
  close: true,
  notes: true,
  note_edit: true,
  note_delete: true,
  attachments: true,
  assignment: true,
  review_requests: true,
  dependencies: true,
  up_next: true,
  close_reasons: true,
  claims: true,
  atomic_batch: true,
  not_working_report: true,
  offline_mutation: true,
  history: true,
  watch: true,
  provider_idempotency: true,
  query_fields: [],
};

const MINUTE = 60_000;
const FIXTURE_NOW = Date.UTC(2026, 0, 1, 0, 1, 2);
const projectApiPath = (id: string) => `/__hotsheet/project-api/${id}`;
const hostSocketPath = (id: string) => `/__hotsheet/project-api/${id}/rt/host/ws`;
const unsupportedCpu: HostCpuFrame = {
  seq: 0,
  status: 'unsupported',
  sampled_at: null,
  busy_percent: null,
  core_percent: [],
  interval_ms: 2000,
};

/** A live snapshot in the server's exact shape (HS2-JTTQMY); synthetic names only. */
function liveStore(id: string, checkout: string, now: number, overrides: Partial<LiveStoreState> = {}): LiveStoreState {
  const minuteStart = Math.floor(now / MINUTE) * MINUTE;
  return {
    store: id,
    root: `/work/${id}.hs2`,
    name: id,
    checkouts: [checkout],
    epoch_ms: 1,
    revision: 1,
    state: 'active',
    activity: {
      word: 'active',
      active_since_ms: now - 10 * MINUTE,
      stopped_at_ms: null,
      last_progress_ms: now - 2 * MINUTE,
      idle_deadline_ms: null,
      stalled: [],
      halted: [],
      causes: [],
    },
    claims: [
      {
        ticket: `${id}-t`,
        slug: `${id.toUpperCase()}-1`,
        title: 'Synthetic work',
        worker: 'w1',
        phase: 'working',
        claimed_at_ms: now - 10 * MINUTE,
        lease_expires_at_ms: now + 20 * MINUTE,
        eta_at_ms: null,
      },
    ],
    workers: { live: 1, expected: 1 },
    waiting: { count: 0, tickets: [] },
    rates: {
      tokens: {
        window_minutes: 5,
        minutes: [0, 1, 2, 3, 4].map((ago) => ({ start_ms: minuteStart - ago * MINUTE, tokens: 900 })),
        peak_per_minute: 2000,
      },
      tickets_updated: { window_minutes: 60, at_ms: [now - MINUTE, now - 5 * MINUTE], peak_per_hour: 6 },
    },
    ...overrides,
  };
}

/** Open projects through the production shell, with mocked server routes and live state. */
async function openWorkspaceGrid(page: Page, beforeLoad?: () => Promise<void>) {
  await openMockedProjects(page, beforeLoad);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const sidebar = page.locator('#app-left-rail');
  const pager = sidebar.locator('#grid-sidebar-pages');
  await expect(pager).toBeVisible();
  return { sidebar, pager };
}

/** The same three local projects (demo, other, quiet) in the project shell, demo selected. */
async function openMockedProjects(page: Page, beforeLoad?: () => Promise<void>) {
  // The fixture and browser share a clock so token buckets cannot roll over while asserting the gauges.
  await page.clock.setFixedTime(FIXTURE_NOW);
  await page.addInitScript(() => {
    localStorage.setItem('hotsheet.open-projects', JSON.stringify(['/work/demo', '/work/other', '/work/quiet']));
    localStorage.setItem('hotsheet.workspace.active-project-root.v1', '/work/demo');
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname,
      now = FIXTURE_NOW;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = request.postDataJSON().root as string,
        id = `${root.split('/').at(-1)}-checkout`;
      return route.fulfill({
        status: 201,
        json: {
          id,
          root,
          name: root.split('/').at(-1),
          stores: [`${root}.hs2`],
          apiPath: projectApiPath(id),
        },
      });
    }
    if (path.endsWith('/live-state'))
      return route.fulfill({
        json: {
          epoch_ms: 1,
          stores: [
            liveStore('demo', 'demo-checkout', now),
            liveStore('other', 'other-checkout', now, {
              state: 'may_be_stuck',
              activity: { ...liveStore('other', 'other-checkout', now).activity, last_progress_ms: now - 34 * MINUTE },
            }),
            liveStore('quiet', 'quiet-checkout', now, {
              state: 'stopped',
              claims: [],
              workers: { live: 0, expected: 0 },
              activity: {
                ...liveStore('quiet', 'quiet-checkout', now).activity,
                word: 'stopped',
                stopped_at_ms: now - 120 * MINUTE,
              },
            }),
          ],
        },
      });
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git-local',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: '/tickets',
            default: true,
            capabilities,
          },
        ],
      });
    if (path.endsWith('/tickets')) return route.fulfill({ json: ticketsJson(request, []) });
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/permissions') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });

    return route.continue();
  });
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'demo-checkout', channels: ['tickets'] });
  await mockProjectChannels(page, { project: 'other-checkout', channels: ['tickets'] });
  await mockProjectChannels(page, { project: 'quiet-checkout', channels: ['tickets'] });
  await beforeLoad?.();
  await page.goto('/');
  await expect(page.locator('[data-component="app-shell"]')).toBeVisible({ timeout: 10_000 });
}

const storedPage = (page: Page) => page.evaluate(() => localStorage.getItem('hotsheet.terminals.sidebar-page'));
const currentPanel = (pager: ReturnType<Page['locator']>) => pager.locator('[role="tabpanel"]:not([inert])');
/** How far the current page sits from the viewport's start edge; 0 once the pager has settled. */
const pageOffset = (pager: ReturnType<Page['locator']>) =>
  pager.locator('.kui-paged-view__viewport').evaluate((node) => {
    const view = node.parentElement!;
    const target = node.querySelector<HTMLElement>(`[data-paged-view-page="${view.dataset.page}"]`)!;
    return Math.abs(target.getBoundingClientRect().left - node.getBoundingClientRect().left);
  });

test('HS2-EQFKM2 HS2-Y3E10H the Workspace Grid Gauges page shows the compact host readout', async ({
  page,
}, testInfo) => {
  const gib = 1024 ** 3;
  await page.setViewportSize({ width: 1280, height: 900 });
  const { pager } = await openWorkspaceGrid(page, async () => {
    const snapshot = hostHealthFixture('normal');
    snapshot.host.name = 'Grid Studio';
    snapshot.sampled_at = new Date(FIXTURE_NOW).toISOString();
    snapshot.valid_until_ms = FIXTURE_NOW + MINUTE;
    snapshot.signals.memory.available_bytes = 32 * gib;
    snapshot.signals.memory.total_bytes = 32 * gib;
    snapshot.signals.cpu.history = {
      bucket_seconds: 300,
      ends_at: snapshot.sampled_at,
      average_percent: [12, 14, 17],
    };
    await page.route('**/host-health', (route) => route.fulfill({ json: snapshot }));
    await mockHostChannel(page, hostSocketPath('demo-checkout'), { [HOST_CPU_TOPIC]: unsupportedCpu });
  });
  // HS2-Y3E10H: the Project sidebar's compact HostResourceSummary, with no per-disk or per-interface rows.
  const host = currentPanel(pager).locator('[data-host-resource-summary="compact"]');
  await expect(host).toHaveCount(0);
  await pager.getByRole('tab', { name: 'Gauges' }).click();
  await expect(host).toBeVisible();
  await expect(host.getByRole('region', { name: 'RAM: 0%' })).toBeVisible();
  for (const name of [/^CPU: /, /^GPU: /, /^AI: /]) await expect(host.getByRole('region', { name })).toBeVisible();
  await expect(currentPanel(pager).locator('[data-component="host-gauges"]')).toHaveCount(0);
  await expect(currentPanel(pager).locator('[data-host-hardware]')).toHaveCount(0);
  await expect(currentPanel(pager).getByText('Grid Studio')).toHaveCount(0);
  await host.screenshot({ path: testInfo.outputPath('hs2-y3e10h-workspace-grid-gauges.png') });
  await pager.getByRole('tab', { name: 'Triage' }).click();
  await expect(host).toHaveCount(0);
});

test('HS2-0WVTWP the Workspace Grid sidebar pages to Host Stats, the Project sidebar page, and remembers it', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  const snapshot = hostHealthFixture('normal');
  snapshot.host.name = 'Grid Studio';
  snapshot.sampled_at = new Date(FIXTURE_NOW).toISOString();
  snapshot.valid_until_ms = FIXTURE_NOW + MINUTE;
  const { pager } = await openWorkspaceGrid(page, async () => {
    await page.route('**/host-health', (route) => route.fulfill({ json: snapshot }));
    await mockHostChannel(page, hostSocketPath('demo-checkout'), { [HOST_CPU_TOPIC]: unsupportedCpu });
  });
  // The host reported, so Host Stats follows Completion, Gauges, and Triage.
  const dots = pager.getByRole('tablist', { name: 'Sidebar pages' });
  await expect(dots.getByRole('tab')).toHaveCount(4);
  await dots.getByRole('tab', { name: 'Page 4 of 4: Host Stats' }).click();
  await expect(pager).toHaveAttribute('data-page', 'host-stats');
  await expect.poll(() => storedPage(page)).toBe('host-stats');
  const stats = currentPanel(pager).locator('[data-host-stats-page]');
  await expect(stats).toBeVisible();
  await expect(stats.locator('[data-host-header="local"]')).toContainText('Grid Studio');
  for (const section of ['Resources', 'Storage', 'Network'])
    await expect(stats.getByRole('heading', { name: section, exact: true })).toBeVisible();
  await stats.screenshot({ path: testInfo.outputPath('hs2-0wvtwp-workspace-grid-host-stats.png') });
  // The persisted page returns after a reload.
  await page.reload();
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  await expect(pager).toHaveAttribute('data-page', 'host-stats');
  await expect(currentPanel(pager).locator('[data-host-stats-page]')).toBeVisible();
  // Arrow keys page back to Triage like any other page.
  await dots.getByRole('tab', { name: 'Page 4 of 4: Host Stats' }).press('ArrowLeft');
  await expect(pager).toHaveAttribute('data-page', 'triage');
});

test('HS2-0WVTWP a remembered Host Stats page shows Completion while the host has no report', async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem('hotsheet.terminals.sidebar-page', 'host-stats');
  });
  const { pager } = await openWorkspaceGrid(page, async () => {
    await page.route('**/host-health', (route) => route.fulfill({ status: 503, json: { error: 'unavailable' } }));
    await mockHostChannel(page, hostSocketPath('demo-checkout'));
  });
  await expect(pager).toHaveAttribute('data-page', 'completion');
  await expect(pager.getByRole('tablist', { name: 'Sidebar pages' }).getByRole('tab')).toHaveCount(3);
  await expect(pager.locator('[data-host-stats-page]')).toHaveCount(0);
  // The choice is kept for when a report arrives.
  expect(await storedPage(page)).toBe('host-stats');
});

test('HS2-JEFJAC the Gauges page host readout holds its columns still while CPU readings change length', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const sampledAt = new Date(FIXTURE_NOW).toISOString();
  const frame = (seq: number, busy: number): HostCpuFrame => ({
    seq,
    status: 'live',
    sampled_at: sampledAt,
    busy_percent: busy,
    core_percent: [busy, busy, busy, busy],
    interval_ms: 2000,
  });
  const channel = await mockHostChannel(page, hostSocketPath('demo-checkout'), { [HOST_CPU_TOPIC]: frame(1, 8) });
  let seq = 1;
  const publish = (busy: number) => {
    channel.publish(HOST_CPU_TOPIC, frame(++seq, busy));
  };
  await page.setViewportSize({ width: 1440, height: 900 });
  const { sidebar, pager } = await openWorkspaceGrid(page, async () => {
    const snapshot = hostHealthFixture('normal');
    snapshot.sampled_at = sampledAt;
    snapshot.valid_until_ms = FIXTURE_NOW + MINUTE;
    await page.route('**/host-health', (route) => route.fulfill({ json: snapshot }));
  });
  const host = currentPanel(pager).locator('[data-host-resource-summary="compact"]');
  /** Each metric column's left and right edge from the card's left edge, in reading order. */
  const columns = () =>
    host.evaluate((root) => {
      const origin = root.getBoundingClientRect().left;
      return [...root.querySelectorAll(':scope section')].map((node) => {
        const box = node.getBoundingClientRect();
        return [Math.round((box.left - origin) * 2) / 2, Math.round((box.right - origin) * 2) / 2];
      });
    });
  const readings = [88, 100, 8];
  let turn = 0;
  for (const colorScheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme });
    for (const [step, width] of [1440, 1024, 390, 1440].entries()) {
      await page.setViewportSize({ width, height: 900 });
      if (width === 390) {
        // The phone layout opens the operations sidebar as an overlay.
        await page.getByRole('button', { name: 'Show Operations Sidebar' }).click();
        await expect(sidebar).not.toHaveAttribute('aria-hidden', 'true');
      }
      await pager.getByRole('tab', { name: /: Gauges$/ }).click();
      await expect(host).toBeVisible();
      await expect.poll(() => pageOffset(pager)).toBeLessThan(1);
      const label = `${colorScheme} ${width}`;
      const before = await columns();
      expect(before, label).toHaveLength(4);
      for (let index = 0; index < readings.length; index++) {
        const busy = defined(readings[turn++ % readings.length]);
        publish(busy);
        await expect(host.getByRole('region', { name: `CPU: ${busy}%` })).toBeVisible();
        expect(await columns(), `${label} CPU ${busy}%`).toEqual(before);
        expect(await currentPanel(pager).evaluate((node) => node.scrollWidth <= node.clientWidth), label).toBe(true);
        await host.screenshot({
          path: testInfo.outputPath(`hs2-jefjac-${colorScheme}-${step}-${width}-cpu${busy}.png`),
        });
      }
    }
  }
});

test('HS2-A7E4H1 Host Stats goes straight to the per-core meter when switching projects', async ({
  page,
}, testInfo) => {
  test.setTimeout(120_000);
  const sampledAt = new Date(FIXTURE_NOW).toISOString();
  const feeds = {
    'demo-checkout': await mockHostChannel(page, hostSocketPath('demo-checkout')),
    'other-checkout': await mockHostChannel(page, hostSocketPath('other-checkout')),
    'quiet-checkout': await mockHostChannel(page, hostSocketPath('quiet-checkout')),
  };
  const sequences = new Map<keyof typeof feeds, number>();
  const publish = (project: keyof typeof feeds, status: 'live' | 'starting', cores: number[]) => {
    const seq = (sequences.get(project) ?? 0) + 1;
    sequences.set(project, seq);
    const live = status === 'live';
    feeds[project].publish(HOST_CPU_TOPIC, {
      seq,
      status,
      sampled_at: live ? sampledAt : null,
      busy_percent: live ? 40 : null,
      core_percent: cores,
      interval_ms: 2000,
    });
  };
  await page.setViewportSize({ width: 1280, height: 900 });
  await openMockedProjects(page, async () => {
    const snapshot = hostHealthFixture('normal');
    snapshot.sampled_at = sampledAt;
    snapshot.valid_until_ms = FIXTURE_NOW + MINUTE;
    // History is on hand, so the old fallback chart would show if the meter were not held (the reviewer's capture).
    snapshot.signals.cpu.history = { bucket_seconds: 300, ends_at: sampledAt, average_percent: [12, 14, 17] };
    await page.route('**/host-health', (route) => route.fulfill({ json: snapshot }));
  });
  const sidebar = page.getByRole('region', { name: 'Project sidebar' }).first();
  await sidebar.getByRole('tab', { name: 'Page 2 of 2: Host Stats' }).click();
  const host = sidebar.locator('[data-host-resource-summary="page"]');
  const meter = host.locator('[data-component="cpu-core-meter"]');
  const trend = host.getByRole('img', { name: 'Recent CPU usage, percent' });
  await expect(host).toBeVisible();
  // Record any moment the history chart is painted in the sidebar from here on.
  await page.evaluate(() => {
    const seen = window as unknown as { sawCpuTrend: boolean };
    seen.sawCpuTrend = false;
    const check = () => {
      if (document.querySelector('[aria-label="Project sidebar"] [aria-label="Recent CPU usage, percent"]'))
        seen.sawCpuTrend = true;
    };
    new MutationObserver(check).observe(document.body, { subtree: true, childList: true, attributes: true });
    check();
  });
  const sawTrend = () => page.evaluate(() => (window as unknown as { sawCpuTrend: boolean }).sawCpuTrend);

  // First visit to this computer, before any frame: a meter-height skeleton, never the history chart.
  await expect(host.locator('[data-cpu-core-placeholder]')).toBeVisible();
  await host.screenshot({ path: testInfo.outputPath('hs2-a7e4h1-first-skeleton.png') });
  // A starting frame names its cores: the meter's own shape, unlit. Then the live values.
  publish('demo-checkout', 'starting', [0, 0, 0, 0, 0, 0, 0, 0]);
  await expect(meter).toHaveAttribute('data-pending', 'true');
  await expect(meter).toHaveAttribute('data-cores', '8');
  publish('demo-checkout', 'live', [10, 90, 40, 70, 5, 55, 20, 100]);
  await expect(host.getByRole('img', { name: /^8 cores: core 1 10%, core 2 90%/ })).toBeVisible();
  await expect(meter).not.toHaveAttribute('data-pending', 'true');

  // Another project on this computer, its feed still silent: the meter, at once, in this host's layout.
  await page.getByRole('tab', { name: 'other' }).click();
  await expect(page.getByRole('tab', { name: 'other' })).toHaveAttribute('aria-selected', 'true');
  await expect
    .poll(() => [feeds['demo-checkout'].followers(HOST_CPU_TOPIC), feeds['other-checkout'].followers(HOST_CPU_TOPIC)])
    .toEqual([0, 1]);
  await expect(meter).toHaveAttribute('data-pending', 'true');
  await expect(meter).toHaveAttribute('data-cores', '8');
  await expect(host.getByRole('img', { name: '8 cores: waiting for a reading' })).toBeVisible();
  await expect(host.locator('[data-cpu-core-placeholder]')).toHaveCount(0);
  await host.screenshot({ path: testInfo.outputPath('hs2-a7e4h1-switch-pending.png') });
  publish('other-checkout', 'live', [80, 80, 80, 80, 80, 80, 80, 80]);
  await expect(host.getByRole('img', { name: /^8 cores: core 1 80%/ })).toBeVisible();

  // Back to the first project, whose new feed answers with its newest frame.
  await page.getByRole('tab', { name: 'demo' }).click();
  await expect(host.getByRole('img', { name: /^8 cores: core 1 10%, core 2 90%/ })).toBeVisible();

  // The pending meter fits the sidebar at every width and in both schemes (the third project never answers).
  await page.getByRole('tab', { name: 'quiet' }).click();
  await expect(meter).toHaveAttribute('data-pending', 'true');
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    for (const [step, width] of [1280, 760, 390, 1280].entries()) {
      await showProjectSidebarAt(page, width);
      await expect(meter).toHaveAttribute('data-pending', 'true');
      const fit = await host.evaluate((root) => {
        const card = root.getBoundingClientRect();
        const svg = root.querySelector('[data-component="cpu-core-meter"]')!.getBoundingClientRect();
        return { overflow: root.scrollWidth - root.clientWidth, share: svg.width / card.width };
      });
      expect(fit.overflow, `${scheme} ${width}`).toBeLessThanOrEqual(1);
      // Full width, like the live meter (HS2-MKCJZN), never the half-width history chart.
      expect(fit.share, `${scheme} ${width}`).toBeGreaterThan(0.8);
      await host.screenshot({ path: testInfo.outputPath(`hs2-a7e4h1-pending-${scheme}-${step}-${width}.png`) });
    }
  }
  expect(await sawTrend()).toBe(false);
  await expect(trend).toHaveCount(0);
});

test('pages the workspace grid sidebar by dot, arrow key, and trackpad scroll and remembers the page (HS2-EZSQDF)', async ({
  page,
}) => {
  // The app's minimum height (600px) is where a long page must scroll under the dots.
  await page.setViewportSize({ width: 1440, height: 600 });
  const { sidebar, pager } = await openWorkspaceGrid(page);
  // Completion is the default page.
  await expect(pager).toHaveAttribute('data-page', 'completion');
  await expect(currentPanel(pager).locator('[data-component="project-summary"]')).toHaveCount(4);
  const dots = pager.getByRole('tablist', { name: 'Sidebar pages' });
  await expect(dots.getByRole('tab')).toHaveCount(3);
  // Dot click: the gauge page, with live gauges and the state glyph per project.
  await dots.getByRole('tab', { name: 'Page 2 of 3: Gauges' }).click();
  await expect(pager).toHaveAttribute('data-page', 'gauges');
  await expect.poll(() => storedPage(page)).toBe('gauges');
  const gauges = currentPanel(pager);
  await expect(gauges.locator('[data-component="grid-sidebar-gauges"]')).toHaveCount(4);
  await expect(gauges.locator('[data-project-id="other-checkout"] [data-live-word="may_be_stuck"]')).toBeVisible();
  await expect(gauges.locator('[data-project-id="other-checkout"] [data-live-word="may_be_stuck"] title')).toHaveText(
    /no progress for 34 minutes/,
  );
  await expect(gauges.locator('[data-project-id="all"] [data-live-word]')).toHaveCount(0);
  await expect(gauges.locator('[data-variant="bare"][data-empty="false"]')).not.toHaveCount(0);
  // Project needles read against the All projects scale, the sum of the three stores' 2k peaks
  // (HS2-VFQM4D): 900 tokens/min is 0.15 of 6k for a project and 2.7k is 0.45 for All projects.
  const demoTokens = gauges.locator('[data-project-id="demo-checkout"] svg[data-tone="brand"]');
  await expect(demoTokens).toHaveAttribute('data-fraction', '0.15');
  await expect(demoTokens).toHaveAccessibleName('Fresh token rate: 900 tokens/min (All projects 24-hour peak 6k)');
  const allTokens = gauges.locator('[data-project-id="all"] svg[data-tone="brand"]');
  await expect(allTokens).toHaveAttribute('data-fraction', '0.45');
  await expect(allTokens).toHaveAccessibleName('Fresh token rate: 2.7k tokens/min (24-hour peak 6k)');
  await page.screenshot({ path: 'target/visual-captures/hs2-ezsqdf-gauges-1440.png' });
  await page.screenshot({ path: 'target/visual-captures/hs2-vfqm4d-gauges-1440.png' });

  // The dots stay fixed at the sidebar bottom while the page scrolls underneath them.
  const before = await dots.boundingBox();
  const scroller = currentPanel(pager);
  const overflow = await scroller.evaluate((node) => node.scrollHeight - node.clientHeight);
  expect(overflow).toBeGreaterThan(0);
  await scroller.evaluate((node) => {
    node.scrollTop = node.scrollHeight;
  });
  await expect.poll(() => scroller.evaluate((node) => node.scrollTop)).toBeGreaterThan(0);
  expect(await dots.boundingBox()).toEqual(before);
  const sidebarBox = (await sidebar.boundingBox())!;
  expect(before!.y + before!.height).toBeLessThanOrEqual(sidebarBox.y + sidebarBox.height);
  expect(before!.y + before!.height).toBeGreaterThan(sidebarBox.y + sidebarBox.height - 24);

  // Arrow key on the focused dot: the triage page, sorted by need.
  await dots.getByRole('tab', { name: 'Page 2 of 3: Gauges' }).press('ArrowRight');
  await expect(pager).toHaveAttribute('data-page', 'triage');
  await expect(dots.getByRole('tab', { name: 'Page 3 of 3: Triage' })).toBeFocused();
  const triage = currentPanel(pager);
  await expect
    .poll(() =>
      triage
        .locator('[data-grid-sidebar-group]')
        .evaluateAll((groups) => groups.map((group) => group.getAttribute('data-project-id'))),
    )
    .toEqual(['all', 'other-checkout', 'demo-checkout', 'quiet-checkout']);
  await expect(triage.locator('[data-live-word="stopped"]')).toContainText('Stopped');
  await expect(triage.locator('[data-live-word="may_be_stuck"]')).toContainText('May be stuck');
  await expect(triage.locator('[data-live-word="may_be_stuck"]')).toContainText('OTHER-1 · working');
  await expect(triage.getByText('34 minutes')).toHaveCount(0);
  // Statistics are off by default, so every triage row is Kerf's display row: a named group with no
  // action, at full contrast rather than a dimmed disabled button (HS2-CB0QBX, HS2-YJQWXX).
  const stuck = triage.locator('[data-live-word="may_be_stuck"]');
  await expect(stuck).toHaveAttribute('role', 'group');
  await expect(stuck).not.toHaveAttribute('data-action');
  const rows = triage.locator('[data-live-word], [data-triage-summary]');
  await expect(rows).toHaveCount(4);
  await expect(rows.and(triage.locator('[role="group"]'))).toHaveCount(4);
  await expect(triage.locator('button[data-live-word], button[data-triage-summary]')).toHaveCount(0);
  expect(await stuck.evaluate((node) => getComputedStyle(node).opacity)).toBe('1');
  await page.screenshot({ path: 'target/visual-captures/hs2-ezsqdf-triage-1440.png' });

  // A horizontal trackpad scroll settles on the previous page. The arrow key updates data-page at
  // once while the viewport is still smooth-scrolling to triage; a wheel delivered mid-animation is
  // absorbed by that scroll's snap, so wait for the pager to settle first (HS2-24XBNR).
  await expect.poll(() => pageOffset(pager)).toBeLessThan(1);
  const viewportBox = (await pager.locator('.kui-paged-view__viewport').boundingBox())!;
  await page.mouse.move(viewportBox.x + viewportBox.width / 2, viewportBox.y + 80);
  // Scroll most of a page, as a short swipe does. A full page width lands exactly on the gauges
  // snap point, and WebKit snaps a phaseless wheel tick (the only kind Playwright can synthesize
  // there) on to the next point in its direction, so the step must not land on a snap point
  // (HS2-RHJB8B). Every engine settles 60% of a page on the nearer, previous page.
  await page.mouse.wheel(-Math.round(viewportBox.width * 0.6), 0);
  await expect(pager).toHaveAttribute('data-page', 'gauges');
  await expect.poll(() => storedPage(page)).toBe('gauges');

  // The page persists for this viewer across a reload.
  await page.reload();
  await expect(page.locator('[data-component="app-shell"]')).toBeVisible({ timeout: 10_000 });
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  await expect(page.locator('#grid-sidebar-pages')).toHaveAttribute('data-page', 'gauges');
  await expect(
    currentPanel(page.locator('#grid-sidebar-pages')).locator('[data-component="grid-sidebar-gauges"]'),
  ).toHaveCount(4);
});

test('jumps between grid sidebar pages without animation under reduced motion (HS2-EZSQDF)', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.setViewportSize({ width: 1280, height: 800 });
  const { pager } = await openWorkspaceGrid(page);
  const viewport = pager.locator('.kui-paged-view__viewport');
  await expect(viewport).toHaveCSS('scroll-behavior', 'auto');
  await pager.getByRole('tab', { name: 'Page 3 of 3: Triage' }).click();
  await expect(pager).toHaveAttribute('data-page', 'triage');
  // With no smooth scroll, the viewport is already on the triage page.
  await expect
    .poll(() =>
      viewport.evaluate((node) => {
        const target = node.querySelector<HTMLElement>('[data-paged-view-page="triage"]')!;
        return Math.abs(target.getBoundingClientRect().left - node.getBoundingClientRect().left);
      }),
    )
    .toBeLessThan(1);
});

for (const colorScheme of ['light', 'dark'] as const) {
  test(`keeps the grid sidebar pages aligned wide to narrow to wide in ${colorScheme} (HS2-KBRZTN)`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme });
    await page.setViewportSize({ width: 1440, height: 900 });
    const { sidebar, pager } = await openWorkspaceGrid(page);
    for (const [width, label] of [
      [1440, 'wide'],
      [1024, 'medium'],
      [1440, 'wide-again'],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      for (const name of ['Completion', 'Gauges', 'Triage']) {
        await pager.getByRole('tab', { name: new RegExp(`: ${name}$`) }).click();
        await expect(pager).toHaveAttribute('data-page', name.toLowerCase());
        // The current page is snapped into the view, not half-scrolled after a resize.
        await expect
          .poll(() =>
            pager.locator('.kui-paged-view__viewport').evaluate((node) => {
              const view = node.parentElement as HTMLElement;
              const target = node.querySelector<HTMLElement>(`[data-paged-view-page="${view.dataset.page}"]`)!;
              return Math.abs(target.getBoundingClientRect().left - node.getBoundingClientRect().left);
            }),
          )
          .toBeLessThan(1);
        // No horizontal overflow inside a page.
        expect(await currentPanel(pager).evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
        await page.screenshot({
          path: `target/visual-captures/hs2-ezsqdf-${name.toLowerCase()}-${label}-${colorScheme}.png`,
        });
      }
    }
    // Narrow: the phone layout opens the operations sidebar as an overlay; the dots stay in it.
    await page.setViewportSize({ width: 390, height: 844 });
    const show = page.getByRole('button', { name: 'Show Operations Sidebar' });
    await expect(show).toBeVisible();
    await show.click();
    await expect(sidebar).not.toHaveAttribute('aria-hidden', 'true');
    await expect(pager.getByRole('tablist', { name: 'Sidebar pages' })).toBeInViewport();
    await pager.getByRole('tab', { name: /: Gauges$/ }).click();
    await expect(pager).toHaveAttribute('data-page', 'gauges');
    await expect(pager.getByRole('tab', { name: /: Gauges$/ })).toHaveAttribute('aria-selected', 'true');
    await expect.poll(() => pageOffset(pager)).toBeLessThan(1);
    expect(await currentPanel(pager).evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
    await page.screenshot({ path: `target/visual-captures/hs2-ezsqdf-gauges-narrow-${colorScheme}.png` });
  });
}

for (const colorScheme of ['light', 'dark'] as const) {
  test(`HS2-0WVTWP keeps the Host Stats page fitted wide to medium to narrow to wide in ${colorScheme}`, async ({
    page,
    browserName,
  }, testInfo) => {
    await page.emulateMedia({ colorScheme });
    await page.setViewportSize({ width: 1440, height: 900 });
    const snapshot = hostHealthFixture('crossed');
    snapshot.host.name = 'Grid Studio';
    snapshot.sampled_at = new Date(FIXTURE_NOW).toISOString();
    snapshot.valid_until_ms = FIXTURE_NOW + MINUTE;
    const { sidebar, pager } = await openWorkspaceGrid(page, async () => {
      await page.route('**/host-health', (route) => route.fulfill({ json: snapshot }));
      await mockHostChannel(page, hostSocketPath('demo-checkout'), { [HOST_CPU_TOPIC]: unsupportedCpu });
    });
    const hostStats = pager.getByRole('tab', { name: /: Host Stats$/ });
    const captureTitle = process.env.HOTSHEET_HOST_TITLE_CAPTURE;
    const fitted = async (label: string) => {
      await expect(pager).toHaveAttribute('data-page', 'host-stats');
      await expect(currentPanel(pager).locator('[data-host-stats-page]')).toBeVisible();
      await expect.poll(() => pageOffset(pager)).toBeLessThan(1);
      // HS2-H2P7Q9: the machine name and its freshness label read as one heading group.
      const header = currentPanel(pager).locator('[data-host-header="local"]');
      await expect(header.getByRole('heading', { name: 'Grid Studio', level: 2 })).toBeVisible();
      await expect(header.getByText('This computer · updated just now', { exact: true })).toBeVisible();
      const heading = await header.evaluate((root) => {
        const name = root.querySelector('h2')!;
        const status = Array.from(root.querySelectorAll('[data-component="text"]')).find((text) =>
          text.textContent.startsWith('This computer ·'),
        )!;
        const callout = root.querySelector('[data-host-callout]')!;
        const range = document.createRange();
        range.selectNodeContents(name);
        const nameBox = range.getBoundingClientRect();
        range.selectNodeContents(status);
        const statusBox = range.getBoundingClientRect();
        return {
          gap: statusBox.top - nameBox.bottom,
          leftDelta: statusBox.left - nameBox.left,
          leftInset: nameBox.left - root.getBoundingClientRect().left,
          calloutGap: callout.getBoundingClientRect().top - statusBox.bottom,
          nameSize: getComputedStyle(name).fontSize,
          nameWeight: getComputedStyle(name).fontWeight,
          nameColor: getComputedStyle(name).color,
        };
      });
      if (captureTitle) {
        console.log(`H2_METRICS ${browserName} ${colorScheme} ${label} ${JSON.stringify(heading)}`);
        await header.screenshot({ path: testInfo.outputPath(`host-title-${label}-${colorScheme}.png`) });
      }
      // No horizontal overflow inside the page; the host callout and cards wrap within it.
      expect(await currentPanel(pager).evaluate((node) => node.scrollWidth <= node.clientWidth)).toBe(true);
      await page.screenshot({
        path: `target/visual-captures/hs2-0wvtwp-host-stats-${label}-${colorScheme}-${browserName}.png`,
      });
      expect(heading.gap, 'space between host name and freshness').toBeGreaterThanOrEqual(0);
      expect(heading.gap, 'space between host name and freshness').toBeLessThanOrEqual(10);
      expect(Math.abs(heading.leftDelta)).toBeLessThan(1);
      expect(heading.leftInset).toBeGreaterThan(0);
      expect(heading.calloutGap).toBeGreaterThanOrEqual(10);
      expect(heading.nameSize).toBe('16px');
    };
    if (captureTitle) {
      await page.setViewportSize({ width: 2048, height: 1128 });
      await hostStats.click();
      await fitted('reference-wide');
    }
    for (const [width, label] of [
      [1440, 'wide'],
      [1024, 'medium'],
    ] as const) {
      await page.setViewportSize({ width, height: 900 });
      await hostStats.click();
      await fitted(label);
    }
    // Narrow: the phone layout's operations sidebar overlay keeps the page.
    await page.setViewportSize({ width: 390, height: 844 });
    await page.getByRole('button', { name: 'Show Operations Sidebar' }).click();
    await expect(sidebar).not.toHaveAttribute('aria-hidden', 'true');
    // The overlay has slid fully in before the page is judged.
    await expect.poll(async () => Math.round((await currentPanel(pager).boundingBox())?.x ?? -1)).toBe(0);
    await fitted('narrow');
    await page.setViewportSize({ width: 1440, height: 900 });
    await expect(sidebar).toBeVisible();
    await fitted('wide-again');
  });
}

test('HS2-JTN08X uses standard heading typography for the three marked Host Stats sections', async ({
  page,
}, testInfo) => {
  await page.setViewportSize({ width: 2048, height: 1128 });
  const snapshot = hostHealthFixture('crossed');
  snapshot.host.name = 'Workshop Mac';
  snapshot.sampled_at = new Date(FIXTURE_NOW).toISOString();
  snapshot.valid_until_ms = FIXTURE_NOW + MINUTE;
  await openMockedProjects(page, async () => {
    await page.route('**/host-health', (route) => route.fulfill({ json: snapshot }));
    await mockHostChannel(page, hostSocketPath('demo-checkout'), { [HOST_CPU_TOPIC]: unsupportedCpu });
  });
  const sidebar = page.getByRole('region', { name: 'Project sidebar' }).first();
  const pager = sidebar.locator('#project-sidebar-pages');
  await page.evaluate(async () => {
    await document.fonts.ready;
  });
  const viewsHeading = currentPanel(pager)
    .getByRole('navigation', { name: 'Ticket Views' })
    .locator('[data-component="list-header"]')
    .getByText('Views', { exact: true });
  let standardFontSize = '';
  await expect
    .poll(
      async () => {
        standardFontSize = await viewsHeading.evaluateAll((matches) => {
          if (matches.length !== 1) return '';
          const [text] = matches;
          return text!.isConnected && text!.getClientRects().length > 0 ? getComputedStyle(text!).fontSize : '';
        });
        return Number.parseFloat(standardFontSize);
      },
      { message: 'The current Project panel has a rendered Views heading font size' },
    )
    .toBeGreaterThan(0);
  await pager.getByRole('tab', { name: 'Page 2 of 2: Host Stats' }).click();
  await expect(pager).toHaveAttribute('data-page', 'host-stats');
  const host = currentPanel(pager).locator('[data-host-stats-page]');
  const headingNames = ['Resources', 'Storage', 'Network'];
  const capture = process.env.HOTSHEET_HOST_HEADINGS_CAPTURE;
  for (const scheme of ['light', 'dark'] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    for (const [step, width] of [2048, 1100, 390, 2048].entries()) {
      await showProjectSidebarAt(page, width, width === 2048 ? 1128 : 900);
      await expect(host).toBeVisible();
      await expect.poll(() => pageOffset(pager)).toBeLessThan(1);
      const heading = (name: string) => host.getByRole('heading', { name, exact: true, level: 2 });
      for (const name of headingNames) await expect(heading(name)).toBeVisible();
      const metrics = await host.evaluate((root, names) => {
        const box = root.getBoundingClientRect();
        const labels = Array.from(root.querySelectorAll('h2'));
        const range = document.createRange();
        return {
          width: box.width,
          overflow: root.scrollWidth - root.clientWidth,
          headings: names.map((label) => {
            const heading = labels.find((element) => element.textContent.trim() === label)!;
            const text = heading.querySelector('[data-component="text"]') ?? heading;
            range.selectNodeContents(text);
            const bounds = range.getBoundingClientRect();
            return {
              label,
              size: getComputedStyle(text).fontSize,
              left: bounds.left - box.left,
              right: bounds.right - box.left,
            };
          }),
        };
      }, headingNames);
      if (capture) {
        const key = `${scheme}-${step}-${width}`;
        console.log(`JTN_METRICS ${key} ${JSON.stringify({ standardFontSize, ...metrics })}`);
        await heading('Resources').scrollIntoViewIfNeeded();
        await page.screenshot({ path: testInfo.outputPath(`host-headings-resources-${key}.png`) });
        await heading('Network').scrollIntoViewIfNeeded();
        await page.screenshot({ path: testInfo.outputPath(`host-headings-network-${key}.png`) });
      }
      expect(metrics.overflow).toBeLessThanOrEqual(1);
      for (const reading of metrics.headings) {
        expect(reading.size, reading.label).toBe(standardFontSize);
        expect(reading.left).toBeGreaterThanOrEqual(0);
        expect(reading.right).toBeLessThanOrEqual(metrics.width);
      }
    }
  }
});
