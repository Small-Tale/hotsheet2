import { expect, type Page, test, type WebSocketRoute } from '@playwright/test';

import { REALTIME_PROTOCOL } from '../src/realtime-protocol';
import { remoteProjectId } from '../src/remote-projects/identity';
import { appRequests } from './app-requests';
import { routeAllFeaturesOn } from './feature-areas-route';
import { openMockedProject, projectTab } from './open-mocked-project';
import { mockProjectChannels } from './project-channels-fixture';
import { showProjectSidebarAt } from './project-sidebar-layout';
import { ticketsJson } from './ticket-page-fixture';

/**
 * HS2-6DPA11: the host keeps project sessions only in its process memory, so after a host restart an
 * open page's project requests answer 404 "Project session is not open." The routed host plays that
 * real contract (the bridge's 404 body, a per-project 404 inside the change multiplex, and a
 * `closed` answer to a WebSocket subscription), drops the bridge socket to restart mid-test, and
 * holds a session again only once the page reopens the project's root. The page must reopen it
 * itself, without a reload, and re-read the project.
 *
 * HS2-NEABX6: a remote-binding tab's session lives in the same host registry, so the routed host also
 * plays the host's remote routes. The page must reopen the tab through the reviewed remote open
 * (`POST /__hotsheet/remotes/<binding>/projects/<checkout>/open`), never a local folder open, and send
 * no credentials: the host keeps those.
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
const BINDING = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
const REMOTE_ID = remoteProjectId(BINDING, 'peer-checkout');
const remoteProject = {
  ...project,
  id: REMOTE_ID,
  root: REMOTE_ID,
  name: 'peer.test · Peer',
  remoteHost: 'peer.test',
  stores: [],
  apiPath: `/__hotsheet/project-api/${encodeURIComponent(REMOTE_ID)}`,
};
const remoteServer = {
  id: BINDING,
  label: 'Peer',
  origin: 'http://peer.test:8787',
  identity: { server_id: BINDING, ca_fingerprint: null },
  revision: 1,
  revoked: false,
  last_failure: null,
  last_confirmed_checkouts: [{ id: 'peer-checkout', name: 'Peer', state: 'available', sources: [] }],
  stale: false,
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

async function installHost(page: Page, target: typeof project = project) {
  const remote = target.id === REMOTE_ID;
  const host = {
    /** Whether the host process holds this project's session. A restart forgets it. */
    session: true,
    /** When set, reopening the root fails with this message (a folder that is gone). */
    openFailure: undefined as string | undefined,
    /** HS2-QKYMNJ: the open answers success but the host still holds no session for the project. */
    openWithoutSession: false,
    /** When each change read (multiplexed poll or socket subscription) arrived, in `Date.now()` ms. */
    changeReads: [] as number[],
    /** When each `orchestration/project-type` read arrived (a reopen reads it with the providers). */
    projectTypeReads: [] as number[],
    socket: undefined as WebSocketRoute | undefined,
    opens: [] as unknown[],
    /** Reviewed remote opens, with the body each carried (HS2-NEABX6). */
    remoteOpens: [] as Array<{ path: string; body: string | null }>,
    /** Every project-api request after the restart, with the status it got. */
    afterRestart: [] as string[],
    restarted: false,
    documents: 0,
    /** Subscriptions the bridge answered as held. */
    subscribed: 0,
    realtimeProtocol: undefined as number | undefined,
    realtimeHellos: 0,
  };
  await page.routeWebSocket(/.*/, (socket) => {
    const path = new URL(socket.url()).pathname;
    const protocol = host.realtimeProtocol;
    if (protocol !== undefined && path === `${target.apiPath}/rt/host/ws`) {
      socket.onMessage((raw) => {
        const hello = JSON.parse(String(raw)) as { type: string; protocol?: number };
        if (hello.type !== 'hello') return;
        host.realtimeHellos += 1;
        socket.send(
          JSON.stringify(
            protocol === hello.protocol
              ? { type: 'welcome', protocol, epoch: 'matching-host', seq: 0, heartbeat_ms: 20_000 }
              : { type: 'incompatible', protocol },
          ),
        );
      });
      return;
    }
    if (path !== WS_MUX) {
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
      host.changeReads.push(Date.now());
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
      if (remote) return route.fulfill({ status: 400, json: { error: 'A remote tab is not a local folder.' } });
      if (host.openFailure) return route.fulfill({ status: 400, json: { error: host.openFailure } });
      if (!host.openWithoutSession) host.session = true;
      return route.fulfill({ status: 201, json: project });
    }
    // The host's remote routes (dev-server.ts): the registry, the remembered selection, this
    // computer's approval, and the reviewed open that rebuilds the session from the host's binding.
    if (path === '/__hotsheet/remotes') return route.fulfill({ json: remote ? [remoteServer] : [] });
    if (path === '/__hotsheet/remotes/selected-projects')
      return route.fulfill({ json: remote ? [{ binding_id: BINDING, checkout_id: 'peer-checkout' }] : [] });
    if (path === `/__hotsheet/remotes/${BINDING}/session`) return route.fulfill({ json: { binding_id: BINDING } });
    if (path === `/__hotsheet/remotes/${BINDING}/checkouts`)
      return route.fulfill({ json: { remote: remoteServer, checkouts: remoteServer.last_confirmed_checkouts } });
    if (path === `/__hotsheet/remotes/${BINDING}/projects/peer-checkout/open` && request.method() === 'POST') {
      host.remoteOpens.push({ path, body: request.postData() });
      if (host.openFailure) return route.fulfill({ status: 409, json: { error: host.openFailure } });
      host.session = true;
      return route.fulfill({ status: 201, json: target });
    }
    if (path === MUX) {
      host.changeReads.push(Date.now());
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
    if (path.endsWith('/orchestration/project-type')) host.projectTypeReads.push(Date.now());
    if (path.startsWith(target.apiPath)) {
      if (host.restarted) host.afterRestart.push(`${host.session ? 'served' : '404'} ${request.method()} ${path}`);
      if (!host.session) return route.fulfill({ status: 404, json: { error: LOST } });
    }
    if (path.endsWith('/providers')) return route.fulfill({ json: [] });
    if (
      path.endsWith(`/checkouts/${encodeURIComponent(target.id)}/jobs`) ||
      path.endsWith(`/checkouts/${target.id}/jobs`)
    )
      return route.fulfill({
        // The bridge translates the qualified request, while the paired host returns its native checkout ID.
        json: {
          checkout_id: remote ? 'peer-checkout' : target.id,
          cursor: 0,
          epoch: 'mock-empty',
          jobs: [],
          unreadable: [],
        },
      });
    if (path.endsWith('/tickets')) return route.fulfill({ json: ticketsJson(request, []) });
    if (path.endsWith('/repository/status'))
      return route.fulfill({ json: { ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0 } });
    if (empty.some((suffix) => path.endsWith(suffix))) return route.fulfill({ json: [] });
    if (path.startsWith('/__hotsheet/'))
      return route.fulfill({ status: 404, json: { error: `Unhandled ${request.method()} ${path}` } });
    return route.continue();
  });
  // HS2-SEZK6F: the project's channels (docs/40 §40.18). While the host holds no session the bridge
  // refuses their sockets, so each channel falls back to its long poll, which answers the bridge's 404.
  // The host channel stays the spec's own socket, which a case uses for its protocol answer.
  const channels = await mockProjectChannels(page, {
    project: target.id,
    channels: ['tickets'],
    down: () => !host.session,
  });
  await page.route(
    (url) => url.pathname.startsWith(`${target.apiPath}/rt/`) && url.pathname.endsWith('/poll'),
    async (route) => {
      const path = new URL(route.request().url()).pathname;
      if (path.endsWith('/rt/tickets/poll')) host.changeReads.push(Date.now());
      if (host.restarted) host.afterRestart.push(`${host.session ? 'served' : '404'} GET ${path}`);
      if (host.session) return route.fallback();
      return route.fulfill({ status: 404, json: { error: LOST } });
    },
  );
  page.on('websocket', (socket) => {
    if (new URL(socket.url()).pathname === `${target.apiPath}/rt/tickets/ws`) host.changeReads.push(Date.now());
  });
  return Object.assign(host, { channels });
}

/** The host process restarts: its sessions are gone and the bridge sockets drop. */
async function restartHost(host: Awaited<ReturnType<typeof installHost>>) {
  // The page holds a live bridge subscription before the host goes away: the legacy change mux's while
  // the client still runs it, or its tickets channel (HS2-SEZK6F). After an earlier restart refused
  // its sockets, the channel follows on its long poll until it next starts (docs/40 §40.2, HS2-XJ0KD6).
  await expect
    .poll(() => (host.socket !== undefined && host.subscribed > 0) || host.channels.following('tickets', 'store:'), {
      timeout: 30_000,
    })
    .toBe(true);
  host.subscribed = 0;
  host.session = false;
  host.restarted = true;
  host.channels.restart();
  await host.socket?.close();
  await host.channels.closeSockets();
}

for (const target of [project, { ...remoteProject, remoteHost: 'peer-build-mac.synthetic.example.test' }]) {
  const remote = target.id === REMOTE_ID;
  test(`names the ${remote ? 'paired' : 'local'} incompatible server until it restarts matching (HS2-WY8QZX)`, async ({
    page,
  }, testInfo) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    const host = await installHost(page, target);
    host.realtimeProtocol = REALTIME_PROTOCOL + 1;
    await routeAllFeaturesOn(page);
    await page.goto('/');
    if (!remote) await openMockedProject(page);
    await expect(projectTab(page, target.name)).toBeVisible();
    await showProjectSidebarAt(page, 1440, 900);
    const serverName = 'remoteHost' in target ? target.remoteHost : 'This Computer';
    const message = page.getByText(`${serverName} uses an incompatible protocol.`, { exact: true });
    const notice = page.locator('[data-component="client-update-notice-banner"]').filter({ has: message });
    await expect(notice.getByText('Rebuild and restart Hot Sheet on that machine.')).toBeVisible();
    await expect(page.getByText('Jobs could not be loaded.')).toHaveCount(0);
    await expect(notice.getByRole('button', { name: 'Reload' })).toHaveCount(0);
    const documents = host.documents;
    for (const [label, width] of [
      ['wide', 1440],
      ['medium', 1024],
      ['phone', 390],
      ['wide-return', 1440],
    ] as const) {
      await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
      await expect(notice).toBeInViewport();
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
      await page.screenshot({
        path: testInfo.outputPath(`server-protocol-notice-${label}.png`),
        animations: 'disabled',
      });
    }
    await page.emulateMedia({ colorScheme: 'dark' });
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(notice).toBeInViewport();
    await page.screenshot({
      path: testInfo.outputPath('server-protocol-notice-phone-dark.png'),
      animations: 'disabled',
    });
    await page.setViewportSize({ width: 1440, height: 900 });
    expect(host.realtimeHellos).toBe(1);

    host.realtimeProtocol = REALTIME_PROTOCOL;
    await restartHost(host);
    await expect.poll(() => host.realtimeHellos).toBe(2);
    await expect(notice).toHaveCount(0);
    expect(host.documents).toBe(documents);
    await expect(projectTab(page, target.name)).toBeVisible();
  });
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
      for (const toast of document.querySelectorAll('[data-app-toast]'))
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
    .locator('[data-app-toast]')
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

test('a host restart under an open remote tab reopens it through the reviewed remote open (HS2-NEABX6)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const host = await installHost(page, remoteProject);
  await page.goto('/');
  // The remembered remote tab opens on startup and, with no local project, takes the selection.
  await expect.poll(() => host.remoteOpens.length, { timeout: 30_000 }).toBe(1);
  await expect(page.getByRole('heading', { name: 'Queue', level: 1 })).toBeVisible({ timeout: 30_000 });
  await expect(projectTab(page, remoteProject.name)).toBeVisible();
  const documents = host.documents;

  await restartHost(host);
  // The page reopens the same binding and checkout through the host's reviewed remote open.
  await expect.poll(() => host.remoteOpens.length, { timeout: 30_000 }).toBe(2);
  // It sends no body: the host's binding holds the credential, the page never resends one.
  expect(host.remoteOpens[1]).toEqual({
    path: `/__hotsheet/remotes/${BINDING}/projects/peer-checkout/open`,
    body: null,
  });
  // A remote tab is never reopened as a local folder.
  expect(host.opens).toEqual([]);
  await expect
    .poll(() => host.afterRestart.some((line) => /^served GET .*\/tickets$/u.test(line)), { timeout: 30_000 })
    .toBe(true);
  // Nothing reloaded, the tab stayed under the same id, and no failure notice appeared.
  expect(host.documents).toBe(documents);
  await expect(page.locator(`[data-tab-kind="project"][data-project-id="${REMOTE_ID}"]`)).toBeVisible();
  await expect(page.getByText('Could not reconnect')).toHaveCount(0);

  // A remote reopen the host refuses (the binding was revoked meanwhile) says so once.
  host.openFailure = 'This remote project is unavailable. Retry discovery.';
  await restartHost(host);
  const notice = page
    .locator('[data-app-toast]')
    .getByText(`Could not reconnect ${remoteProject.name} after the host restarted: ${host.openFailure}`);
  await expect(notice).toBeVisible({ timeout: 30_000 });
  for (const [index, width] of [1440, 1024, 390, 1440].entries()) {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
    await expect(notice).toBeInViewport();
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    await page.screenshot({
      path: `target/visual-captures/hs2-neabx6-remote-reconnect-failure-${index === 3 ? 'restored-' : ''}${width}.png`,
      animations: 'disabled',
    });
  }
  expect(host.opens).toEqual([]);
});

test('a reopen that does not restore the session backs off instead of spinning, then recovers (HS2-QKYMNJ)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const host = await installHost(page);
  await page.goto('/');
  await openMockedProject(page);
  await expect(page.getByRole('heading', { name: 'Queue', level: 1 })).toBeVisible();

  // Count each futile-reopen notice as it appears, so one that has already timed out still counts.
  const futile = `Could not reconnect Restart after the host restarted: The host reopened ${project.root}, but the project session is still not open.`;
  await page.evaluate((text) => {
    const state = window as unknown as { futileNotices: number };
    state.futileNotices = 0;
    const seen = new WeakSet<Element>();
    new MutationObserver(() => {
      for (const toast of document.querySelectorAll('[data-app-toast]'))
        if (!seen.has(toast) && toast.textContent.includes(text)) {
          seen.add(toast);
          state.futileNotices += 1;
        }
    }).observe(document.body, { childList: true, subtree: true, characterData: true });
  }, futile);
  const futileNotices = () => page.evaluate(() => (window as unknown as { futileNotices: number }).futileNotices);

  // The host answers every reopen as a success but never holds the session again. Before the fix
  // each futile reopen woke the stream, which reset its backoff: about 260 opens, change reads and
  // project-type reads a second.
  host.openWithoutSession = true;
  const opensBefore = host.opens.length;
  await restartHost(host);
  await expect.poll(() => host.opens.length, { timeout: 30_000 }).toBeGreaterThan(opensBefore);
  const notice = page.locator('[data-app-toast]').getByText(futile);
  await expect(notice).toBeVisible({ timeout: 30_000 });
  for (const [index, width] of [1440, 1024, 390, 1440].entries()) {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
    await expect(notice).toBeInViewport();
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    await page.screenshot({
      path: `target/visual-captures/hs2-qkymnj-futile-reopen-${index === 3 ? 'restored-' : ''}${width}.png`,
      animations: 'disabled',
    });
  }
  const windowStart = Date.now(),
    opensAtStart = host.opens.length;
  await page.waitForTimeout(8_000);
  const inWindow = (times: number[]) => times.filter((at) => at >= windowStart).length;
  // Bounded backoff (1 s doubling) allows a handful of reopens in eight seconds; a spin makes thousands.
  expect(host.opens.length - opensAtStart).toBeLessThanOrEqual(6);
  expect(inWindow(host.projectTypeReads)).toBeLessThanOrEqual(6);
  // The stream's own backoff (500 ms doubling) paces its change reads.
  expect(inWindow(host.changeReads)).toBeLessThanOrEqual(20);
  // The futile reopen is reported once, not per retry (a toast that already timed out still counts).
  expect(await futileNotices()).toBe(1);

  // The host holds the session again on the next reopen: the page recovers without a reload.
  host.openWithoutSession = false;
  const served = host.afterRestart.length;
  await expect
    .poll(() => host.afterRestart.slice(served).some((line) => /^served GET .*\/tickets$/u.test(line)), {
      timeout: 60_000,
    })
    .toBe(true);
  await expect(projectTab(page, 'Restart')).toBeVisible();
});
