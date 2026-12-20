import { expect, type Page, test } from '@playwright/test';

import { HOST_NOTIFICATIONS_TOPIC, SYSTEMS_CAPACITY_TOPIC } from '../src/realtime-protocol';
import { appRequests } from './app-requests';
import { mockHostChannel } from './host-channel-fixture';
import { openMockedProject } from './open-mocked-project';
import { mockProjectChannels } from './project-channels-fixture';
import { expectProjectSidebarLayout } from './project-sidebar-layout';
import { proxyFetch } from './real-ticket-server';
import { ticketsJson } from './ticket-page-fixture';

/**
 * HS2-KPJWBK: a long-lived page learns from the host's bridge which client build it serves. The
 * mocked tickets channel plays the real host contract (HS2-00JF6R, HS2-AD0BXV): each channel
 * socket's first `welcome` carries `client_build`, and a host restart drops the socket so the page
 * reconnects and hears it again.
 */
const META = 'meta[name="hotsheet-client-build"]';
const project = {
  id: 'bundle-project',
  root: '/work/bundle',
  name: 'Bundle',
  stores: ['/work/bundle.hs2'],
  apiPath: '/__hotsheet/project-api/bundle-project',
  compatibility: { kind: 'compatible', revisionMismatch: false, sourceStale: false, canRestartServer: false },
};

/** One editable ticket for the draft-flush tests (HS2-TDTWF5); the queue is otherwise empty. */
const ticketRow = {
  connection_id: 'git-local',
  native_id: '01',
  qualified_id: 'git-local:01',
  id: '01',
  slug: 'HS2-DRAFT',
  title: 'Draft across a reload',
  category: 'feature',
  priority: 'default',
  status: 'started',
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-09-01T00:00:00Z',
  updated_at: '2026-09-14T00:00:00Z',
};
const gitProvider = {
  connection_id: 'git-local',
  provider: 'git',
  display_name: 'Hot Sheet Git',
  locator: '/tickets',
  default: true,
  capabilities: {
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
  },
};

async function installHost(page: Page, withTicket = false) {
  const host = {
    served: undefined as string | undefined,
    /** The bundle id the next document load is stamped with; undefined keeps the dev server's id. */
    documentBuild: undefined as string | undefined,
    requests: [] as string[],
    /** The ticket's stored details and the details body of every PATCH it received, in order. */
    details: 'Intro',
    token: 'T0',
    patches: [] as string[],
    /** When set, a PATCH gets this status and body: the reply of a host that has no project session. */
    patchFailure: undefined as { status: number; json: object } | undefined,
    /** Ticket writes, their settled answers, and document loads in the order they happened. */
    timeline: [] as string[],
    /** While set, a PATCH's answer waits for this gate, so a test can see whether the page waits for it. */
    patchGate: undefined as Promise<void> | undefined,
  };
  const fullTicket = () => ({
    store: 'git-local',
    ...ticketRow,
    details: host.details,
    blocked_reason: null,
    notes: [],
    attachments: [],
    concurrency_token: host.token,
  });
  await page.routeWebSocket(/.*/, (socket) => {
    // Until HS2-S17XGB removes the legacy stream, its socket stays open and silent, so it never
    // falls back to polling; every other unmocked socket is refused.
    if (new URL(socket.url()).pathname !== `${project.apiPath}/ws/sync`) void socket.close();
  });
  // HS2-KK9A2V: the current checkout keeps its independent host channel open while its tickets
  // channel delivers client builds. A refused host socket would legitimately start its own long poll.
  const channels = await mockProjectChannels(page, {
    project: project.id,
    channels: ['tickets'],
    clientBuild: () => host.served,
  });
  const hostChannel = await mockHostChannel(page, `${project.apiPath}/rt/host/ws`, {}, [
    SYSTEMS_CAPACITY_TOPIC,
    HOST_NOTIFICATIONS_TOPIC,
  ]);
  page.on('request', (request) => {
    const path = new URL(request.url()).pathname;
    if (path.startsWith('/__hotsheet/')) host.requests.push(`${request.method()} ${path}`);
    if (request.resourceType() === 'document') host.timeline.push('document');
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      path = new URL(request.url()).pathname;
    if (request.resourceType() === 'document' && host.documentBuild) {
      // The "new bundle" a restarted host serves: the same document, stamped with its build id.
      const response = await proxyFetch(route);
      const html = (await response.text()).replace(
        /(<meta name="hotsheet-client-build" content=")[^"]*(")/u,
        `$1${host.documentBuild}$2`,
      );
      return route.fulfill({ response, body: html });
    }
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path.endsWith('/ws/poll')) {
      // Until HS2-S17XGB removes the legacy stream: a genuine long poll, idle until its timeout.
      const query = new URL(request.url()).searchParams;
      if (query.has('since'))
        await new Promise((resolve) => setTimeout(resolve, Math.min(25_000, Number(query.get('timeout_ms') ?? 0))));
      return route.fulfill({ json: { cursor: 1, events: [], overflow: false } }).catch(() => undefined);
    }
    if (path.endsWith('/providers')) return route.fulfill({ json: withTicket ? [gitProvider] : [] });
    if (path.endsWith('/tickets')) return route.fulfill({ json: ticketsJson(request, withTicket ? [ticketRow] : []) });
    if (withTicket && /\/tickets\/(?:git-local%3A)?01$/iu.test(path)) {
      if (request.method() === 'GET') return route.fulfill({ json: fullTicket() });
      if (request.method() === 'PATCH') {
        const body = request.postDataJSON() as { details?: string };
        if (body.details !== undefined) host.patches.push(body.details);
        host.timeline.push('patch');
        await host.patchGate;
        // A page that navigated away cancelled this request; fulfilling it then fails and settles nothing.
        const settle = (answer: Parameters<typeof route.fulfill>[0]) =>
          route.fulfill(answer).then(
            () => host.timeline.push('patch-settled'),
            () => host.timeline.push('patch-cancelled'),
          );
        if (host.patchFailure) return settle(host.patchFailure);
        if (body.details !== undefined) host.details = body.details;
        host.token = `T${host.patches.length}`;
        return settle({ json: fullTicket() });
      }
    }
    if (path.endsWith('/repository/status'))
      return route.fulfill({ json: { ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0 } });
    // The project's other collections are empty; nothing reaches the dev bridge, which has no session.
    if (
      [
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
      ].some((suffix) => path.endsWith(suffix))
    )
      return route.fulfill({ json: [] });
    if (path.startsWith('/__hotsheet/'))
      return route.fulfill({ status: 404, json: { error: `Unhandled ${request.method()} ${path}` } });
    return route.continue();
  });
  return Object.assign(host, { hostChannel, channels });
}

async function openProject(page: Page) {
  await page.goto('/');
  await openMockedProject(page);
  await expect(page.getByRole('heading', { name: 'Queue', level: 1 })).toBeVisible();
}

/**
 * Wait for the app that a Reload started. A routed page has no HTTP cache, so the new document
 * refetches the whole dev module graph (about 770 requests). Under load that outlasts one expect
 * timeout, so wait for the document's load event within the test's budget before looking for the
 * app's first heading (HS2-6NBE3N).
 */
async function reloadedApp(page: Page, navigation: Promise<unknown>) {
  await navigation;
  await page.waitForLoadState('load');
  await expect(page.getByRole('heading', { name: 'Queue', level: 1 })).toBeVisible();
}

const loadedBuild = (page: Page) => page.locator(META).getAttribute('content');

test('a host restart onto a newer client raises the notice, and Reload loads the new bundle (HS2-KPJWBK)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const host = await installHost(page);
  await page.goto('/');
  const loaded = await loadedBuild(page);
  expect(loaded).toMatch(/^dev-/u);
  host.served = loaded!;
  await openProject(page);
  const notice = page.locator('[data-component="client-update-notice-banner"]');
  await expect.poll(() => host.channels.welcomes()).toBeGreaterThan(0);

  // A reconnect to a host that still serves this page's bundle raises nothing.
  const answers = host.channels.welcomes();
  await host.channels.closeSockets('tickets');
  await expect.poll(() => host.channels.welcomes(), { timeout: 30_000 }).toBeGreaterThan(answers);
  await expect(notice).toHaveCount(0);

  // The host restarts onto a newer bundle: the reconnect announces it.
  host.served = 'bundle-0123456789abcdef';
  await host.channels.closeSockets('tickets');
  await expect(notice).toBeVisible({ timeout: 30_000 });
  await expect(notice).toContainText('A newer version of Hot Sheet is available');
  await expect(notice).toHaveAttribute('data-tone', 'info');
  // Wide, medium, narrow, then back to wide: the strip fits and keeps both actions reachable.
  for (const [index, width] of [1440, 1024, 390, 1440].entries()) {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
    await expect(notice.getByRole('button', { name: 'Reload' })).toBeInViewport();
    await expect(notice.getByRole('button', { name: 'Dismiss' })).toBeInViewport();
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
    await page.screenshot({
      path: `target/visual-captures/hs2-kpjwbk-client-update-notice-${index === 3 ? 'restored-' : ''}${width}.png`,
      animations: 'disabled',
    });
  }
  // Nothing reloads on its own.
  expect(await loadedBuild(page)).toBe(loaded);

  // Reload goes through the flush path and loads the bundle the host now serves.
  host.documentBuild = host.served;
  const answersBeforeReload = host.channels.welcomes();
  const navigation = page.waitForEvent('framenavigated', (frame) => frame === page.mainFrame());
  await notice.getByRole('button', { name: 'Reload' }).click();
  await reloadedApp(page, navigation);
  expect(await loadedBuild(page)).toBe('bundle-0123456789abcdef');
  // The reloaded page subscribes again and hears the build it now runs: no notice.
  await expect.poll(() => host.channels.welcomes(), { timeout: 30_000 }).toBeGreaterThan(answersBeforeReload);
  await expect(notice).toHaveCount(0);
});

test('dismissal holds through same-build reconnects and idle or visibility changes add no requests (HS2-KPJWBK)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const host = await installHost(page);
  host.served = 'bundle-fedcba9876543210';
  await openProject(page);
  const notice = page.locator('[data-component="client-update-notice-banner"]');
  await expect(notice).toBeVisible();
  await notice.getByRole('button', { name: 'Dismiss' }).click();
  await expect(notice).toHaveCount(0);
  // The same pair on a reconnect stays dismissed.
  const answers = host.channels.welcomes();
  await host.channels.closeSockets('tickets');
  await expect.poll(() => host.channels.welcomes(), { timeout: 30_000 }).toBeGreaterThan(answers);
  await expect(notice).toHaveCount(0);

  // HS2-EQFKM2: close the CPU gauge surface before measuring requests from the notice.
  await page.getByRole('button', { name: 'Hide Project Sidebar' }).click();
  await expect(page.getByRole('button', { name: 'Show Project Sidebar' })).toBeVisible();
  await expectProjectSidebarLayout(page, false);
  await expect.poll(() => host.hostChannel.followers(HOST_NOTIFICATIONS_TOPIC)).toBe(1);
  // Idle, and across hide/show, the notice issues no bridge requests and opens no new socket.
  const before = host.requests.length,
    sockets = host.channels.sockets(),
    hostSockets = host.hostChannel.opened();
  await page.evaluate(() => {
    for (const state of ['hidden', 'visible'] as const) {
      Object.defineProperty(document, 'visibilityState', { value: state, configurable: true });
      document.dispatchEvent(new Event('visibilitychange'));
    }
  });
  // Idle observation window; the assertion is that nothing happens in it.
  await page.waitForTimeout(3_000);
  expect(host.requests.slice(before)).toEqual([]);
  expect(host.channels.sockets()).toBe(sockets);
  expect(host.hostChannel.opened()).toBe(hostSockets);

  // A later host build announces again despite the earlier dismissal.
  host.served = 'bundle-1111111111111111';
  await host.channels.closeSockets('tickets');
  await expect(notice).toBeVisible({ timeout: 30_000 });
});

const storedDraft = (page: Page) =>
  page.evaluate(() => {
    const entry = Object.entries(localStorage).find(([key]) => key.startsWith('hotsheet.ticket-draft:'));
    return entry ? (JSON.parse(entry[1]) as { draft: string }).draft : undefined;
  });

/** Select the ticket and open its details editor in the inspector. */
async function editDetails(page: Page) {
  await page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-DRAFT"]').click();
  const inspector = page.locator('#app-right-rail');
  await inspector.getByRole('button', { name: 'Edit Ticket details' }).dblclick();
  return inspector.getByRole('textbox', { name: 'Ticket details' });
}

/** Type into the open details editor without blurring it, then press Reload in the newer-client notice. */
async function reloadWithOpenDraft(page: Page, host: Awaited<ReturnType<typeof installHost>>, draft: string) {
  host.served = 'bundle-2222222222222222';
  await openProject(page);
  const notice = page.locator('[data-component="client-update-notice-banner"]');
  await expect(notice).toBeVisible({ timeout: 30_000 });
  const editor = await editDetails(page);
  await editor.fill(draft);
  await expect.poll(() => storedDraft(page)).toBe(draft);
  await expect(editor).toBeFocused();
  // Typing alone never writes (HS2-RE1PS6).
  expect(host.patches).toEqual([]);
  host.documentBuild = host.served;
  host.timeline.length = 0;
  // Hold the save's answer until the host has received it, so a reload that does not wait for the
  // save shows up as a document load before the settled answer.
  let release = () => {};
  host.patchGate = new Promise((resolve) => {
    release = resolve;
  });
  const navigation = page.waitForEvent('framenavigated', (frame) => frame === page.mainFrame());
  await notice.getByRole('button', { name: 'Reload' }).click();
  await expect.poll(() => host.patches).toEqual([draft]);
  host.patchGate = undefined;
  release();
  await reloadedApp(page, navigation);
  expect(await loadedBuild(page)).toBe('bundle-2222222222222222');
}

test('Reload in the newer-client notice saves an open details draft before the page reloads (HS2-TDTWF5)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const host = await installHost(page, true);
  const draft = 'Intro\n- typed, never blurred, then Reload';
  await reloadWithOpenDraft(page, host, draft);
  // Exactly one write carried the whole draft, and the reload waited for its answer.
  expect(host.patches).toEqual([draft]);
  expect(host.timeline).toEqual(['patch', 'patch-settled', 'document']);
  expect(host.details).toBe(draft);
  // The committed save cleared the recovery copy, so the reopened editor shows the saved text, restoring nothing.
  expect(await storedDraft(page)).toBeUndefined();
  const editor = await editDetails(page);
  await expect(editor).toHaveValue(draft);
  await expect(page.locator('[data-app-toast]', { hasText: 'Restored an unsaved edit.' })).toHaveCount(0);
  expect(host.patches).toEqual([draft]);
});

test('a Reload whose draft save fails on a restarted host restores the draft from its recovery copy (HS2-TDTWF5)', async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1440, height: 900 });
  const host = await installHost(page, true);
  // The dev bridge's reply when the restarted host no longer holds this page's project session.
  host.patchFailure = { status: 404, json: { error: 'Project session is not open.' } };
  const draft = 'Intro\n- typed before the host restarted';
  await reloadWithOpenDraft(page, host, draft);
  // The save was attempted before the reload, failed, and the page reloaded anyway.
  expect(host.patches).toEqual([draft]);
  expect(host.timeline).toEqual(['patch', 'patch-settled', 'document']);
  expect(host.details).toBe('Intro');
  expect(await storedDraft(page)).toBe(draft);

  // The host has its session again; reopening the editor restores the draft and the next blur saves it.
  host.patchFailure = undefined;
  const editor = await editDetails(page);
  await expect(editor).toHaveValue(draft);
  await expect(page.locator('[data-app-toast]')).toContainText('Restored an unsaved edit.');
  await editor.blur();
  await expect.poll(() => host.details).toBe(draft);
  await expect.poll(() => storedDraft(page)).toBeUndefined();
});
