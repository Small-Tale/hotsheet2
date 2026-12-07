import { expect, type Page, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';
import { showProjectSidebarAt } from './project-sidebar-layout';
import { waitForSettledMotion } from './settled-motion';

// HS2-F3FTCF: the sidebar command groups' disclosure arrows are borderless nested glyphs, so they end on
// the same column as the command rows' trailing type icons, not on the rows' bordered edge (Kerf
// interaction conventions, "Plan the surface"; KF-HZKKK9 gave the ListHeader toggle the ListItem inset).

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
const command = (id: string, title: string, kind: 'ai' | 'shell', group: string, icon: string, color?: string) => ({
  id,
  title,
  kind,
  ...(kind === 'ai' ? { prompt: title } : { command: `echo ${id}` }),
  group,
  icon,
  ...(color ? { color } : {}),
});
const commands = [
  command('verify', 'Verify project', 'shell', '', 'circle-check-big'),
  command('hygiene', 'Check Code Hygiene', 'ai', 'Quality', 'soap-dispenser-droplet', '#f97316'),
  command('everything', 'Everything', 'ai', 'Quality', 'balloon'),
  command('status', 'git status', 'shell', 'Git', 'git-compare', '#3b82f6'),
  command('push', 'git push', 'shell', 'Git', 'git-compare-arrows'),
];

async function mockProject(page: Page) {
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/demo' } });
    if (path.endsWith('/commands') && request.method() === 'GET') return route.fulfill({ json: commands });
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
          items: [],
          counts: {
            total: 0,
            queued: 0,
            backlog: 0,
            archive: 0,
            trash: 0,
            open: 0,
            up_next: 0,
            active: 0,
            started: 0,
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
    if (path.endsWith('/ws/poll')) {
      if (url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      return;
    }
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
}

/** The right edges of every section and group arrow and every command row's trailing type icon, in CSS pixels. */
function columns(page: Page) {
  return page.locator('[data-component="command-navigation"]').evaluate((root) => {
    const right = (node: Element) => node.getBoundingClientRect().right;
    const headers = [...root.querySelectorAll('button[aria-expanded]')];
    return {
      arrows: headers.map((button) => {
        const glyphs = [...button.querySelectorAll('svg')];
        return right(glyphs[glyphs.length - 1]);
      }),
      trailing: [...root.querySelectorAll('.command-navigation__type svg')].map(right),
      rows: [...root.querySelectorAll('.command-navigation__command')].map(right),
    };
  });
}

test('aligns sidebar group disclosure arrows with command trailing icons (HS2-F3FTCF)', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await mockProject(page);
  await page.goto('/');
  await openMockedProject(page);
  const navigation = page.locator('[data-component="command-navigation"]');
  await expect(navigation.getByRole('button', { name: 'git push' })).toBeVisible();
  for (const [label, width, height, scheme] of [
    ['wide', 1600, 900, 'light'],
    ['medium', 1100, 800, 'light'],
    ['narrow', 390, 844, 'light'],
    ['wide-again', 1600, 900, 'light'],
    ['wide-dark', 1600, 900, 'dark'],
    ['narrow-dark', 390, 844, 'dark'],
  ] as const) {
    await page.emulateMedia({ colorScheme: scheme });
    await showProjectSidebarAt(page, width, height);
    await waitForSettledMotion(page);
    await expect(navigation.getByRole('button', { name: 'git push' })).toBeVisible();
    const measured = await columns(page);
    expect(measured.arrows).toHaveLength(3);
    expect(measured.trailing.length).toBeGreaterThan(0);
    // Both columns sit inside the rows' bordered edge, on the rows' nested-content inset.
    for (const row of measured.rows) expect(row - measured.trailing[0]).toBeGreaterThan(0);
    for (const arrow of measured.arrows)
      for (const icon of measured.trailing)
        expect(Math.abs(arrow - icon), `${label} arrow vs icon`).toBeLessThanOrEqual(0.5);
    await navigation.screenshot({ path: testInfo.outputPath(`hs2-f3ftcf-${label}.png`), animations: 'disabled' });
  }
});
