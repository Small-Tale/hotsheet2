import { expect, test } from '@playwright/test';

import type { LiveStoreState } from '../src/api';
import { appRequests } from './app-requests';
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
function sharedStore(): LiveStoreState {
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
  };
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
    if (path.endsWith('/tickets')) return route.fulfill({ json: ticketsJson(request, rows) });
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
    if (path.endsWith('/ws/poll'))
      return route.fulfill({
        json: { cursor: Number(url.searchParams.get('since') ?? 0), events: [], overflow: false },
      });
    return route.continue();
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto('/');
  await expect(page.locator('[data-component="app-shell"]')).toBeVisible({ timeout: 10_000 });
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
