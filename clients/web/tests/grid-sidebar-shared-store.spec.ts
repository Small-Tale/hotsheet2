import { expect, type Route, test } from '@playwright/test';

import type { LiveStoreState, SourceCompletion } from '../src/api';
import { remoteProjectId } from '../src/remote-projects/identity';
import { appRequests } from './app-requests';
import { mockProjectChannels } from './project-channels-fixture';
import { waitForAppShell } from './start-screen';
import { ticketsJson } from './ticket-page-fixture';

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
const NOW = Date.UTC(2026, 0, 1, 0, 1, 2);

/** One live store linked by both open tabs, in the server's shape; synthetic names only. */
function sharedStore(overrides: Partial<LiveStoreState> = {}): LiveStoreState {
  return {
    store: 'shared',
    root: '/work/shared.hs2',
    name: 'shared',
    checkouts: ['demo-checkout', 'twin-checkout'],
    epoch_ms: 1,
    revision: 1,
    state: 'active',
    activity: {
      word: 'active',
      active_since_ms: NOW - 600_000,
      stopped_at_ms: null,
      last_progress_ms: NOW - 120_000,
      idle_deadline_ms: null,
      stalled: [],
      halted: [],
      causes: [],
    },
    claims: [],
    workers: { live: 1, expected: 1 },
    waiting: { count: 0, tickets: [] },
    rates: {
      tokens: { window_minutes: 5, minutes: [], peak_per_minute: 0 },
      tickets_updated: { window_minutes: 60, at_ms: [], peak_per_hour: 0 },
    },
    ...overrides,
  };
}

function gridAppResponse(route: Route, url: URL) {
  const path = url.pathname;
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
}

test('counts a project open in two tabs once in All projects (HS2-AZX4H6)', async ({ page }, testInfo) => {
  await page.clock.setFixedTime(NOW);
  await page.addInitScript(() => {
    localStorage.setItem('hotsheet.open-projects', JSON.stringify(['/work/demo', '/work/twin']));
    localStorage.setItem('hotsheet.workspace.active-project-root.v1', '/work/demo');
  });
  // Two started tickets per tab: each tab reports 2 in progress, as both read the same store.
  const rows = ['A', 'B'].map((suffix) => ({
    connection_id: 'git-local',
    native_id: suffix,
    qualified_id: `git-local:${suffix}`,
    id: suffix,
    slug: `HS2-SHARE${suffix}`,
    title: `Synthetic shared ${suffix}`,
    status: 'started',
    up_next: false,
    feedback_needed: false,
    tags: [],
    blocked_by: [],
    claim_count: 0,
  }));
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = request.postDataJSON().root as string,
        id = `${root.split('/').at(-1)}-checkout`;
      return route.fulfill({
        status: 201,
        json: {
          id,
          root,
          name: root.split('/').at(-1),
          stores: ['/work/shared.hs2'],
          apiPath: `/__hotsheet/project-api/${id}`,
        },
      });
    }
    if (path.endsWith('/live-state')) return route.fulfill({ json: { epoch_ms: 1, stores: [sharedStore()] } });
    if (path.endsWith('/tickets')) return route.fulfill({ json: ticketsJson(request, rows) });
    return gridAppResponse(route, url);
  });
  // HS2-SEZK6F: each project's change events arrive on its mocked channels.
  for (const project of ['demo-checkout', 'twin-checkout']) await mockProjectChannels(page, { project });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/');
  await waitForAppShell(page);
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
  const operations = page.getByRole('region', { name: 'Terminal operations sidebar' }),
    completion = operations.locator('[data-grid-sidebar-page="completion"]'),
    summaries = completion.locator('[data-component="project-summary"]');
  await expect(summaries).toHaveCount(3);
  await expect(completion.getByText('All projects')).toBeVisible();
  // Each tab shows its own 2 in progress; All projects counts the shared store once.
  const inProgress = summaries.getByText(/^\d+ in progress$/);
  await expect(inProgress).toHaveText(['2 in progress', '2 in progress', '2 in progress']);
  await page.screenshot({ path: testInfo.outputPath('hs2-azx4h6-all-projects-wide.png'), animations: 'disabled' });
  for (const [label, width, height] of [
    ['narrow', 390, 844],
    ['returned-wide', 1440, 900],
  ] as const) {
    await page.setViewportSize({ width, height });
    if (await operations.isVisible())
      await expect(operations.locator('[data-component="project-summary"]').first()).toContainText('in progress');
    await page.screenshot({
      path: testInfo.outputPath(`hs2-azx4h6-all-projects-${label}.png`),
      animations: 'disabled',
    });
  }
  await expect(inProgress).toHaveText(['2 in progress', '2 in progress', '2 in progress']);
});

const PEER = '01ARZ3NDEKTSV4RRFFQ69G5FAV';
const PEER_CHECKOUT = 'mirror-checkout';
const STORE_INSTANCE = '01ARZ3NDEKTSV4RRFFQ69G5FAW';

interface GridStoreTab {
  id: string;
  root: string;
  name: string;
  state: LiveStoreState;
  completed: number;
  started: number;
}

const localClone: GridStoreTab = {
  id: 'local-checkout',
  root: '/work/local-clone',
  name: 'Local clone',
  state: sharedStore({
    store: 'local-clone-store',
    root: '/work/local-clone.hs2',
    checkouts: ['local-checkout'],
    instance_id: STORE_INSTANCE,
    workers: { live: 2, expected: 3 },
  }),
  completed: 2,
  started: 3,
};
const peerId = remoteProjectId(PEER, PEER_CHECKOUT);
const remoteClone: GridStoreTab = {
  ...localClone,
  id: peerId,
  root: peerId,
  name: 'Peer · Mirror',
  state: sharedStore({
    store: 'peer-clone-store',
    root: '/peer/mirror.hs2',
    checkouts: [PEER_CHECKOUT],
    instance_id: STORE_INSTANCE,
    workers: { live: 2, expected: 3 },
  }),
};
const legacy: GridStoreTab = {
  id: 'legacy-checkout',
  root: '/work/legacy',
  name: 'Legacy',
  state: sharedStore({
    store: 'legacy-store',
    root: '/work/legacy.hs2',
    checkouts: ['legacy-checkout'],
    workers: { live: 1, expected: 2 },
  }),
  completed: 4,
  started: 1,
};

function projectPath(tab: GridStoreTab) {
  return `/__hotsheet/project-api/${encodeURIComponent(tab.id)}`;
}

function openedGridTab(route: Route, tab: GridStoreTab, remoteHost?: string) {
  return route.fulfill({
    status: 201,
    json: {
      id: tab.id,
      root: tab.root,
      name: tab.name,
      stores: [tab.state.root],
      apiPath: projectPath(tab),
      ...(remoteHost ? { remoteHost } : {}),
    },
  });
}

function gridTickets(route: Route, tab: GridStoreTab) {
  const rows = Array.from({ length: tab.started + tab.completed }, (_, index) => {
    const id = `synthetic-${index}`;
    return {
      connection_id: 'git-local',
      native_id: id,
      qualified_id: `git-local:${id}`,
      id,
      slug: `HS2-ROW${index}`,
      title: `Synthetic ticket ${index}`,
      status: index < tab.started ? 'started' : 'completed',
      up_next: false,
      feedback_needed: false,
      tags: [],
      blocked_by: [],
      claim_count: 0,
    };
  });
  const page = ticketsJson(route.request(), rows);
  if (!('counts' in page) || !page.counts) return route.fulfill({ json: page });
  const completion = { started: tab.started, completed_today: tab.completed, completion_trend: [tab.completed] };
  const sources: SourceCompletion[] = tab.state.instance_id
    ? [{ source: `instance:${tab.state.instance_id}`, ...completion }]
    : [];
  return route.fulfill({
    json: { ...page, counts: { ...page.counts, ...completion, ...(sources.length ? { sources } : {}) } },
  });
}

for (const colorScheme of ['light', 'dark'] as const) {
  test(`counts one Git store reached through local and peer tabs in ${colorScheme} (HS2-Z01H0N)`, async ({
    page,
  }, testInfo) => {
    await page.emulateMedia({ colorScheme, reducedMotion: 'reduce' });
    await page.clock.setFixedTime(NOW);
    await page.addInitScript(
      ({ roots, active }) => {
        localStorage.setItem('hotsheet.open-projects', JSON.stringify(roots));
        localStorage.setItem('hotsheet.workspace.active-project-root.v1', active);
      },
      { roots: [localClone.root, legacy.root], active: localClone.root },
    );
    const binding = {
      id: PEER,
      label: 'Peer',
      origin: 'http://peer.test:8787',
      identity: { server_id: PEER, ca_fingerprint: null },
      revision: 1,
      revoked: false,
      last_failure: null,
      stale: false,
      last_confirmed_checkouts: [{ id: PEER_CHECKOUT, name: 'Mirror', state: 'available', sources: [] }],
    };
    const tabs = [localClone, remoteClone, legacy];
    await page.routeWebSocket('**/ws/**', (socket) => {
      void socket.close();
    });
    await page.route(appRequests, async (route) => {
      const request = route.request(),
        url = new URL(request.url()),
        path = url.pathname;
      if (path === '/__hotsheet/remotes') return route.fulfill({ json: [binding] });
      if (path === '/__hotsheet/remotes/selected-projects')
        return route.fulfill({ json: [{ binding_id: PEER, checkout_id: PEER_CHECKOUT }] });
      if (path === `/__hotsheet/remotes/${PEER}/session`) return route.fulfill({ json: { binding_id: PEER } });
      if (path === `/__hotsheet/remotes/${PEER}/checkouts`)
        return route.fulfill({ json: { remote: binding, checkouts: binding.last_confirmed_checkouts } });
      if (path === `/__hotsheet/remotes/${PEER}/projects/${PEER_CHECKOUT}/open` && request.method() === 'POST')
        return openedGridTab(route, remoteClone, 'Peer');
      if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
        const { root } = request.postDataJSON() as { root: string };
        const tab = tabs.find((candidate) => candidate.root === root);
        if (tab) return openedGridTab(route, tab);
        return route.fulfill({ status: 404, json: { error: 'Unknown synthetic checkout' } });
      }
      if (path.startsWith('/__hotsheet/remotes/'))
        return route.fulfill({ status: 404, json: { error: 'Unknown synthetic remote route' } });
      const tab = tabs.find((candidate) => path.startsWith(`${projectPath(candidate)}/`));
      if (tab && path.endsWith('/live-state'))
        return route.fulfill({
          json: {
            epoch_ms: 1,
            stores: tab === remoteClone ? [remoteClone.state] : [localClone.state, legacy.state],
          },
        });
      if (tab && path.endsWith('/tickets')) return gridTickets(route, tab);
      return gridAppResponse(route, url);
    });
    // HS2-SEZK6F: each tab's change events arrive on its mocked channels.
    for (const tab of tabs) await mockProjectChannels(page, { project: tab.id });
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto('/');
    // HS2-RFW32G: a Windows boot that never ran ("Could not load /src/main.tsx", HS2-BHXWGP) fails
    // here with the boot's diagnostics instead of as a missing Local clone tab.
    await waitForAppShell(page);
    for (const tab of tabs) await expect(page.getByRole('tab', { name: new RegExp(tab.name) })).toBeVisible();
    await page.getByRole('button', { name: 'Workspace Grid' }).click();
    const sidebar = page.getByRole('region', { name: 'Terminal operations sidebar' }),
      pager = sidebar.locator('#grid-sidebar-pages'),
      completion = sidebar.locator('[data-grid-sidebar-page="completion"]'),
      triage = sidebar.locator('[data-grid-sidebar-page="triage"]');
    const group = (scope: typeof completion, id: string) =>
      scope.locator(`[data-grid-sidebar-group][data-project-id="${id}"]`);
    const expected = [{ id: 'all', completed: 6, started: 4 }, ...tabs];
    for (const [label, width, height] of [
      ['wide', 1440, 900],
      ['medium', 1024, 800],
      ['narrow', 390, 844],
      ['returned-wide', 1440, 900],
    ] as const) {
      await page.setViewportSize({ width, height });
      if (label === 'narrow') {
        await page.getByRole('button', { name: 'Show Operations Sidebar' }).click();
        await expect(sidebar).not.toHaveAttribute('aria-hidden', 'true');
      }
      await expect(sidebar).toBeVisible();
      await pager.getByRole('tab', { name: /: Completion$/ }).click();
      await expect(pager).toHaveAttribute('data-page', 'completion');
      await expect(completion.locator('[data-component="project-summary"]')).toHaveCount(4);
      for (const entry of expected) {
        const summary = group(completion, entry.id);
        await expect(summary.getByText(`${entry.completed} completed today`, { exact: true })).toBeVisible();
        await expect(summary.getByText(`${entry.started} in progress`, { exact: true })).toBeVisible();
      }
      await page.screenshot({
        path: testInfo.outputPath(`hs2-z01h0n-completion-${label}.png`),
        animations: 'disabled',
      });
      await pager.getByRole('tab', { name: /: Triage$/ }).click();
      await expect(pager).toHaveAttribute('data-page', 'triage');
      await expect(group(triage, 'all').getByText('3 of 5', { exact: true })).toBeVisible();
      for (const tab of tabs) {
        const { live, expected: workersExpected } = tab.state.workers;
        await expect(group(triage, tab.id).locator('[data-live-word="active"]')).toHaveAttribute(
          'title',
          new RegExp(`${live} of ${workersExpected} workers live`),
        );
      }
      await page.screenshot({ path: testInfo.outputPath(`hs2-z01h0n-triage-${label}.png`), animations: 'disabled' });
    }
  });
}
