import { expect, type Locator, type Page, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';
import { mockProjectChannels } from './project-channels-fixture';

// The workspace grid's ticket sidebar sits on the sidebar's normal surface, not the sunken work
// surface (HS2-ZJX00P), and its list view keeps the 8px side inset the column view has, so the
// groups' rounded corners show (HS2-YPYDV7).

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
const project = {
  id: 'demo',
  root: '/work/demo',
  name: 'Demo',
  stores: ['/work/demo.hs2'],
  apiPath: '/__hotsheet/project-api/demo',
  needsTicketSetup: false,
  needsHs1Migration: false,
  hs1ImportCompleted: false,
  hs1CleanupEligible: false,
};
const row = (slug: string, title: string, status: string, group?: string) => ({
  connection_id: 'git-local',
  native_id: slug,
  qualified_id: `git-local:${slug}`,
  id: slug,
  slug,
  title,
  category: 'feature',
  priority: 'default',
  status,
  up_next: false,
  feedback_needed: false,
  tags: ['synthetic'],
  blocked_by: [],
  claim_count: 0,
  ...(group ? { group } : {}),
  created_at: '2026-09-01T00:00:00Z',
  updated_at: '2026-09-14T00:00:00Z',
});
const rows = [
  row('HS2-GROUP1', 'First grouped synthetic ticket', 'not_started', 'Alpha group'),
  row('HS2-GROUP2', 'Second grouped synthetic ticket with a longer title that wraps', 'not_started', 'Alpha group'),
  row('HS2-GROUP3', 'Third grouped synthetic ticket', 'started', 'Beta group'),
  row('HS2-GROUP4', 'Fourth grouped synthetic ticket', 'not_started', 'Beta group'),
  row('HS2-LOOSE1', 'An ungrouped synthetic ticket', 'not_started'),
  row('HS2-DONE01', 'A completed synthetic ticket', 'completed', 'Alpha group'),
];

async function mockProject(page: Page) {
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/demo' } });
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
    if (path.endsWith('/tickets') && request.method() === 'GET')
      return route.fulfill({
        json: {
          items: rows,
          counts: {
            total: rows.length,
            queued: rows.length,
            backlog: 0,
            archive: 0,
            trash: 0,
            open: 5,
            up_next: 0,
            active: 1,
            started: 1,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    if (path.endsWith('/views')) return route.fulfill({ json: [] });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'demo' });
  await page.goto('/');
  await openMockedProject(page);
  await expect(page.locator('[data-ticket-slug="HS2-GROUP1"]').first()).toBeVisible();
  await page.getByRole('button', { name: 'Workspace Grid' }).click();
}

/** The rail's scrolling pane content: the element whose background the sunken appearance paints. */
function railScroller(rail: Locator) {
  return rail.locator('[data-component="terminal-ticket-rail-list"]').locator('xpath=..');
}

/** Each visible group card's inline insets from the rail's scrolling content box. */
async function groupInsets(rail: Locator) {
  return rail.locator('[data-component="terminal-ticket-rail-list"]').evaluate((list) => {
    const scroller = list.parentElement as HTMLElement,
      box = scroller.getBoundingClientRect(),
      groups = [...list.querySelectorAll<HTMLElement>('[data-component="ticket-group"], .ticket-list__segment')];
    return groups.map((group) => {
      const rect = group.getBoundingClientRect();
      return {
        start: Math.round(rect.left - box.left),
        end: Math.round(box.right - (scroller.offsetWidth - scroller.clientWidth) - rect.right),
      };
    });
  });
}

const surfaceColor = (page: Page) =>
  page.evaluate(() => {
    const probe = document.createElement('div');
    probe.style.background = 'var(--wa-color-surface-default)';
    document.body.append(probe);
    const color = getComputedStyle(probe).backgroundColor;
    probe.remove();
    return color;
  });

for (const scheme of ['light', 'dark'] as const) {
  test(`workspace grid ticket sidebar uses the normal surface and insets list groups (${scheme}) (HS2-ZJX00P, HS2-YPYDV7)`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme: scheme });
    await page.setViewportSize({ width: 1440, height: 900 });
    await mockProject(page);
    const rail = page.locator('#app-right-rail');
    await expect(rail.locator('[data-component="terminal-ticket-rail-list"]')).toBeVisible();
    const scroller = railScroller(rail);
    // HS2-ZJX00P: no lowered fill behind the list; the scroller is transparent over the sidebar surface.
    for (const mode of ['list', 'columns'] as const) {
      if (mode === 'columns') await rail.getByRole('button', { name: /Columns View/ }).click();
      else await expect(rail.locator('[data-component="ticket-list"]')).toBeVisible();
      await expect(scroller).not.toHaveAttribute('data-appearance', 'sunken');
      const fill = await scroller.evaluate((node) => getComputedStyle(node).backgroundColor);
      expect(['rgba(0, 0, 0, 0)', await surfaceColor(page)]).toContain(fill);
      await rail.screenshot({ path: test.info().outputPath(`hs2-zjx00p-rail-${mode}-${scheme}.png`) });
    }
    await rail.getByRole('button', { name: /List View/ }).click();
    await expect(rail.locator('[data-component="ticket-list"]')).toBeVisible();
    // HS2-YPYDV7: every list group sits 8px in from both sides of the scrolling content.
    for (const width of [1440, 1100, 1700, 1440]) {
      await page.setViewportSize({ width, height: 900 });
      await expect.poll(() => groupInsets(rail)).toEqual(expect.arrayContaining([{ start: 8, end: 8 }]));
      const insets = await groupInsets(rail);
      expect(insets.length).toBeGreaterThan(1);
      for (const inset of insets) expect(inset).toEqual({ start: 8, end: 8 });
      await rail.screenshot({ path: test.info().outputPath(`hs2-ypydv7-rail-list-${width}-${scheme}.png`) });
    }
  });
}
