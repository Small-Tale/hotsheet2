import { expect, type Page, test, type WebSocketRoute } from '@playwright/test';

import { appRequests } from './app-requests';
import { openMockedProject, projectTab } from './open-mocked-project';
import { ticketsJson } from './ticket-page-fixture';

/**
 * HS2-6DPA11: the host keeps project sessions only in its process memory, so after a host restart an
 * open page's project requests answer 404 "Project session is not open." The routed host plays that
 * real contract (the bridge's 404 body, a per-project 404 inside the change multiplex, and a
 * `closed` answer to a WebSocket subscription), drops the bridge socket to restart mid-test, and
 * holds a session again only once the page reopens the project's root. The page must reopen it
 * itself, without a reload, and re-read the project.
 */
const MUX = '/__hotsheet/change-mux/poll';
const WS_MUX = '/__hotsheet/change-mux/ws';
const LOST = 'Project session is not open.';
const project = {
  id: 'restart-project',
  root: '/work/restart',
  name: 'Restart',
  stores: ['/work/restart.hs2'],
  apiPath: '/__hotsheet/project-api/restart-project',
  changeMuxPath: MUX,
  compatibility: { kind: 'compatible', revisionMismatch: false, sourceStale: false, canRestartServer: false },
};
const empty = [
  '/corrupt-tickets',
  '/commands',
  '/command-groups',
  '/command-runs',
  '/views',
  '/terminals',
  '/permissions',
  '/connections',
  '/drive/sessions',
  '/notifications',
  '/migration-jobs',
];

async function installHost(page: Page) {
  const host = {
    /** Whether the host process holds this project's session. A restart forgets it. */
    session: true,
    /** When set, reopening the root fails with this message (a folder that is gone). */
    openFailure: undefined as string | undefined,
    socket: undefined as WebSocketRoute | undefined,
    opens: [] as unknown[],
    /** Every project-api request after the restart, with the status it got. */
    afterRestart: [] as string[],
    restarted: false,
    documents: 0,
    /** Subscriptions the bridge answered as held. */
    subscribed: 0,
  };
  await page.routeWebSocket(/.*/, (socket) => {
    if (new URL(socket.url()).pathname !== WS_MUX) {
      void socket.close();
      return;
    }
    host.socket = socket;
    socket.onMessage((raw) => {
      const command = JSON.parse(String(raw)) as {
        type: string;
        client: string;
        project: string;
        subscription: number;
      };
      if (command.type !== 'subscribe') return;
      if (host.session) host.subscribed += 1;
      socket.send(
        JSON.stringify({
          version: 2,
          // The bridge closes a subscription it cannot resolve to a session.
          type: host.session ? 'subscribed' : 'closed',
          client: command.client,
          project: command.project,
          subscription: command.subscription,
        }),
      );
    });
  });
  page.on('request', (request) => {
    if (request.resourceType() === 'document') host.documents += 1;
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      path = new URL(request.url()).pathname;
    if (path === '/__hotsheet/projects/open') {
      host.opens.push(request.postDataJSON());
      if (host.openFailure) return route.fulfill({ status: 400, json: { error: host.openFailure } });
      host.session = true;
      return route.fulfill({ status: 201, json: project });
    }
    if (path === MUX) {
      const polls = (request.postDataJSON() as { polls: { project: string; since?: number; timeout_ms: number }[] })
        .polls;
      if (host.session && polls.every((poll) => poll.since !== undefined && poll.timeout_ms > 0))
        await new Promise((resolve) => setTimeout(resolve, Math.min(2_000, ...polls.map((poll) => poll.timeout_ms))));
      return route
        .fulfill({
          json: {
            version: 1,
            results: polls.map((poll) =>
              host.session
                ? { project: poll.project, status: 200, body: { cursor: 1, events: [], overflow: false } }
                : { project: poll.project, status: 404, body: { error: LOST } },
            ),
          },
        })
        .catch(() => undefined);
    }
    if (path.startsWith(project.apiPath)) {
      if (host.restarted) host.afterRestart.push(`${host.session ? 'served' : '404'} ${request.method()} ${path}`);
      if (!host.session) return route.fulfill({ status: 404, json: { error: LOST } });
    }
    if (path.endsWith('/ws/poll')) return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
    if (path.endsWith('/providers')) return route.fulfill({ json: [] });
    if (path.endsWith(`/checkouts/${project.id}/jobs`))
      return route.fulfill({
        json: { checkout_id: project.id, cursor: 0, epoch: 'mock-empty', jobs: [], unreadable: [] },
      });
    if (path.endsWith('/tickets')) return route.fulfill({ json: ticketsJson(request, []) });
    if (path.endsWith('/repository/status'))
      return route.fulfill({ json: { ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0 } });
    if (empty.some((suffix) => path.endsWith(suffix))) return route.fulfill({ json: [] });
    if (path.startsWith('/__hotsheet/'))
      return route.fulfill({ status: 404, json: { error: `Unhandled ${request.method()} ${path}` } });
    return route.continue();
  });
  return host;
}

/** The host process restarts: its sessions are gone and the bridge socket drops. */
async function restartHost(host: Awaited<ReturnType<typeof installHost>>) {
  // The page holds a live bridge subscription before the host goes away.
  await expect.poll(() => host.socket !== undefined && host.subscribed > 0, { timeout: 30_000 }).toBe(true);
  host.subscribed = 0;
  host.session = false;
  host.restarted = true;
  await host.socket!.close();
}

test('a host restart under an open page reopens the project without a reload (HS2-6DPA11)', async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const host = await installHost(page);
  await page.goto('/');
  await openMockedProject(page);
  await expect(page.getByRole('heading', { name: 'Queue', level: 1 })).toBeVisible();
  expect(host.opens).toHaveLength(1);
  const documents = host.documents;

  await restartHost(host);
  // The page notices the lost session and reopens the same root, as a reload would.
  await expect.poll(() => host.opens.length, { timeout: 30_000 }).toBe(2);
  expect(host.opens[1]).toEqual(expect.objectContaining({ root: project.root }));
  // Its stream resyncs at once and re-reads the project through the restored session.
  await expect
    .poll(() => host.afterRestart.filter((line) => line.startsWith('served GET')).length, { timeout: 30_000 })
    .toBeGreaterThan(0);
  await expect
    .poll(() => host.afterRestart.some((line) => /^served GET .*\/tickets$/u.test(line)), { timeout: 30_000 })
    .toBe(true);
  // Nothing reloaded, the tab stayed, and no failure notice appeared.
  expect(host.documents).toBe(documents);
  await expect(projectTab(page, 'Restart')).toBeVisible();
  await expect(page.getByText('Could not reconnect')).toHaveCount(0);

  // A second restart later in the same page recovers the same way.
  await restartHost(host);
  await expect.poll(() => host.opens.length, { timeout: 30_000 }).toBe(3);
  expect(host.documents).toBe(documents);
});

test('a project the restarted host cannot reopen says so once, then recovers on a later retry (HS2-6DPA11)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const host = await installHost(page);
  await page.goto('/');
  await openMockedProject(page);
  await expect(page.getByRole('heading', { name: 'Queue', level: 1 })).toBeVisible();

  // Count each time the notice appears, so a toast that has already timed out still counts.
  await page.evaluate(() => {
    const state = window as unknown as { reconnectNotices: number };
    state.reconnectNotices = 0;
    const seen = new WeakSet<Element>();
    new MutationObserver(() => {
      for (const toast of document.querySelectorAll('wa-toast-item'))
        if (!seen.has(toast) && toast.textContent.includes('Could not reconnect')) {
          seen.add(toast);
          state.reconnectNotices += 1;
        }
    }).observe(document.body, { childList: true, subtree: true, characterData: true });
  });
  const notices = () => page.evaluate(() => (window as unknown as { reconnectNotices: number }).reconnectNotices);
  host.openFailure = 'The project folder is not available.';
  await restartHost(host);
  const notice = page
    .locator('wa-toast-item')
    .getByText('Could not reconnect Restart after the host restarted: The project folder is not available.');
  await expect(notice).toBeVisible({ timeout: 30_000 });
  for (const [index, width] of [1440, 1024, 390, 1440].entries()) {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
    await expect(notice).toBeInViewport();
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    await page.screenshot({
      path: `target/visual-captures/hs2-6dpa11-reconnect-failure-${index === 3 ? 'restored-' : ''}${width}.png`,
      animations: 'disabled',
    });
  }
  // The stream keeps retrying on its bounded backoff; a failed retry adds no second notice.
  const opens = host.opens.length;
  await expect.poll(() => host.opens.length, { timeout: 45_000 }).toBeGreaterThan(opens);
  expect(await notices()).toBe(1);

  // The folder is back: the next retry reopens it and the project is read again.
  host.openFailure = undefined;
  const served = host.afterRestart.length;
  await expect
    .poll(() => host.afterRestart.slice(served).some((line) => /^served GET .*\/tickets$/u.test(line)), {
      timeout: 60_000,
    })
    .toBe(true);
});
