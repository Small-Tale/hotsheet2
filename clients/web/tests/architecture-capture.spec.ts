import { mkdir, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';

import { expect, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';
import { proxyFetch, realTicketServer, routeProjectChangeSocket } from './real-ticket-server';
import { seedLocalGitTickets } from './real-ticket-fixture';

test.use({ video: 'on' });

// An opt-in capture for the HS2-MW7T1C architecture spike. The shipped client and a real isolated
// Rust server handle ticket search; only project selection and unrelated shell endpoints are stubbed.
test('captures the real client search across the wire', async ({ page }) => {
  test.skip(process.env.HOTSHEET_ARCHITECTURE_CAPTURE !== '1', 'Opt-in architecture capture');
  test.setTimeout(180_000);
  const output = resolve('..', '..', 'spikes', 'architecture-explorer', 'real-capture');
  await mkdir(output, { recursive: true });
  const server = await realTicketServer({
    autoCommit: true,
    seed: (fixture) => seedLocalGitTickets(fixture, [{ status: 'not_started', count: 12 }]).then(() => undefined),
  });
  const query = 'Scale ticket 3';
  const capture: {
    provenance: string;
    query: string;
    steps: Array<{ key: string; image: string; client: unknown; server: unknown; wire: unknown }>;
  } = {
    provenance:
      'Real Hot Sheet web client and isolated Rust server; synthetic Git ticket store. Project picker shell is stubbed.',
    query,
    steps: [],
  };
  let searchStarted!: () => void;
  let serverAnswered!: () => void;
  let releaseBrowser!: () => void;
  const started = new Promise<void>((resolveStarted) => {
    searchStarted = resolveStarted;
  });
  const answered = new Promise<void>((resolveAnswered) => {
    serverAnswered = resolveAnswered;
  });
  const held = new Promise<void>((resolveHeld) => {
    releaseBrowser = resolveHeld;
  });
  let observed: Record<string, unknown> = {};
  let heldFirstSearch = false;
  try {
    const project = {
      id: 'demo-checkout',
      root: server.root,
      name: 'Architecture demo',
      stores: [server.store],
      apiPath: '/__hotsheet/project-api/demo-checkout',
      needsTicketSetup: false,
      needsHs1Migration: false,
      hs1ImportCompleted: false,
      hs1CleanupEligible: false,
    };
    await page.route(appRequests, async (route) => {
      const url = new URL(route.request().url()),
        path = url.pathname;
      if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path))
        return route.fulfill({ status: 201, json: project });
      if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: server.root } });
      if (
        path.endsWith('/views') ||
        path.endsWith('/terminals') ||
        path.endsWith('/connections') ||
        path.endsWith('/commands') ||
        path.endsWith('/command-runs') ||
        path.endsWith('/corrupt-tickets')
      )
        return route.fulfill({ json: [] });
      if (path.endsWith('/repository/status'))
        return route.fulfill({
          json: {
            branch: 'main',
            ahead: 0,
            behind: 0,
            staged: 0,
            unstaged: 0,
            untracked: 0,
            conflicted: 0,
            clean: true,
          },
        });
      if (path.endsWith('/ws/poll') && url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      return route.continue();
    });
    await page.route('**/__hotsheet/project-api/demo-checkout/providers', async (route) => {
      const response = await proxyFetch(route, {
        url: `${server.url}/providers`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
      });
      await route.fulfill({ response });
    });
    await page.route('**/__hotsheet/project-api/demo-checkout/checkouts/demo-checkout/**', async (route) => {
      const incoming = new URL(route.request().url());
      const path = incoming.pathname.replace(
        '/__hotsheet/project-api/demo-checkout/checkouts/demo-checkout',
        `/checkouts/${server.checkoutId}`,
      );
      const isCapturedSearch =
        incoming.pathname.endsWith('/tickets') && incoming.searchParams.get('text') === query && !heldFirstSearch;
      if (isCapturedSearch) {
        heldFirstSearch = true;
        observed = {
          method: route.request().method(),
          path: '/checkouts/{checkout}/tickets',
          query: Object.fromEntries(incoming.searchParams),
          phase: 'server processing',
        };
        searchStarted();
      }
      const startedAt = performance.now();
      const response = await proxyFetch(route, {
        url: `${server.url}${path}${incoming.search}`,
        headers: { ...route.request().headers(), 'X-Hotsheet-Secret': server.secret },
      });
      if (isCapturedSearch) {
        const body = (await response.json()) as {
          items?: Array<{ slug?: string; title?: string }>;
          next_cursor?: string;
          source_errors?: string[];
        };
        observed = {
          ...observed,
          phase: 'server answered; browser delivery held for capture',
          status: response.status(),
          serverMs: Math.round(performance.now() - startedAt),
          items: body.items?.map((item) => ({ slug: item.slug, title: item.title })) ?? [],
          nextCursor: body.next_cursor ?? null,
          sourceErrors: body.source_errors ?? [],
        };
        serverAnswered();
        await held;
      }
      await route.fulfill({ response });
    });
    await routeProjectChangeSocket(page, server);
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    await openMockedProject(page);
    await expect(page.locator('[data-component="summary-row"]').first()).toBeVisible();

    const snapshot = async () =>
      page.evaluate(() => ({
        searchText: document.querySelector('[role="searchbox"][aria-label="Search tickets"]')?.textContent ?? '',
        visibleRows: [...document.querySelectorAll<HTMLElement>('[data-component="summary-row"][data-ticket-slug]')]
          .filter((row) => row.getBoundingClientRect().width > 0)
          .map((row) => row.dataset.ticketSlug)
          .slice(0, 16),
        searchOpen: Boolean(document.querySelector('[role="searchbox"][aria-label="Search tickets"]')),
      }));
    const frame = async (key: string, serverState: unknown, wire: unknown) => {
      const image = `${key}.png`;
      await page.screenshot({ path: resolve(output, image), animations: 'disabled' });
      capture.steps.push({ key, image, client: await snapshot(), server: serverState, wire });
    };
    await frame('01-project-open', { phase: 'idle', tickets: 12 }, { phase: 'none' });
    await page.getByRole('button', { name: 'Search tickets', exact: true }).first().click();
    await expect(page.getByRole('searchbox', { name: 'Search tickets' })).toBeVisible();
    await frame('02-search-open', { phase: 'idle', tickets: 12 }, { phase: 'none' });
    await page.getByRole('searchbox', { name: 'Search tickets' }).fill(query);
    await started;
    await frame('03-request-sent', { phase: 'request received' }, observed);
    await answered;
    await frame(
      '04-server-answered',
      { phase: 'answered', rows: (observed.items as unknown[])?.length ?? 0 },
      observed,
    );
    releaseBrowser();
    await expect(page.getByText('Scale ticket 3', { exact: true })).toBeVisible();
    await expect(page.locator('[data-component="summary-row"][data-ticket-slug="ST-00000003"]')).toBeVisible();
    await frame(
      '05-results-rendered',
      { phase: 'idle after response', rows: 1 },
      { ...observed, phase: 'HTTP 200 delivered to client' },
    );
    await writeFile(resolve(output, 'capture.json'), `${JSON.stringify(capture, null, 2)}\n`);
    await writeFile(resolve(output, 'capture-data.js'), `window.HS2_CAPTURE = ${JSON.stringify(capture)};\n`);
  } finally {
    releaseBrowser();
    const video = page.video();
    await page.close().catch(() => undefined);
    if (video) await video.saveAs(resolve(output, 'actual-client.webm'));
    await server.stop();
  }
});
