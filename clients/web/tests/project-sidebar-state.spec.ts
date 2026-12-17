import { expect, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { routeAllFeaturesOn } from './feature-areas-route';
import { openMockedProject } from './open-mocked-project';
import { ticketChangeEvent } from './server-event-fixtures';
import { waitForSettledMotion } from './settled-motion';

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
const project = (id: string, root: string) => ({
  id,
  root,
  name: root.split('/').at(-1),
  stores: [`${root}.hs2`],
  apiPath: `/__hotsheet/project-api/${id}`,
});
const ticket = (slug: string, status: string) => ({
  connection_id: 'git-local',
  native_id: slug,
  qualified_id: `git-local:${slug}`,
  id: slug,
  slug,
  title: slug,
  status,
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
});

test('never renders one project sidebar with another Project Statistics', async ({ page }) => {
  let releaseOther!: () => void;
  const otherGate = new Promise<void>((resolve) => {
    releaseOther = resolve;
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname,
      other = path.includes('other-checkout');
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = request.postDataJSON().root as string;
      return route.fulfill({
        status: 201,
        json: root === '/work/other' ? project('other-checkout', root) : project('demo-checkout', root),
      });
    }
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/other' } });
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
    if (/\/tickets\/HS2-DEMO1$/.test(path))
      return route.fulfill({
        json: {
          ticket: {
            ...ticket('HS2-DEMO1', 'started'),
            category: 'bug',
            priority: 'default',
            details: '',
            notes: [],
            attachments: [],
            created_at: '2026-09-01T00:00:00Z',
            updated_at: '2026-09-14T00:00:00Z',
          },
        },
      });
    if (path.endsWith('/tickets')) {
      if (other) await otherGate;
      const counts = other
        ? {
            total: 2,
            queued: 2,
            backlog: 0,
            archive: 0,
            open: 2,
            up_next: 0,
            active: 0,
            started: 1,
            completed_today: 1,
            completion_trend: [0, 0, 0, 0, 1, 0, 1],
          }
        : {
            total: 5,
            queued: 5,
            backlog: 0,
            archive: 0,
            open: 5,
            up_next: 0,
            active: 0,
            started: 4,
            completed_today: 2,
            completion_trend: [0, 1, 0, 2, 0, 1, 2],
          };
      return route.fulfill({
        json: {
          items: other
            ? [ticket('HS2-OTHER1', 'started'), ticket('HS2-OTHER2', 'not_started')]
            : [ticket('HS2-DEMO1', 'started')],
          counts,
        },
      });
    }
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/ws/poll'))
      return route.fulfill({
        json: { cursor: Number(url.searchParams.get('since') ?? 0), events: [], overflow: false },
      });
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  await routeAllFeaturesOn(page);
  await page.goto('/');
  await page.getByRole('button', { name: 'Open Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await page.locator('input[name="project-root"]').evaluate((node: HTMLElement & { value: string }, value) => {
    node.value = value;
  }, '/work/hotsheet2');
  await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
  const summary = page.locator('#app-left-rail [data-component="project-summary"]'),
    chart = summary.getByRole('img');
  await expect(summary).toHaveAccessibleName('Open project statistics: 2 completed today, 4 in progress');
  await expect(chart).toHaveAttribute('aria-label', 'Tickets completed over the last 7 days: 0, 1, 0, 2, 0, 1, 2');
  await page.getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(page.getByRole('tab', { name: 'other' })).toHaveAttribute('aria-selected', 'true');
  await expect(summary).toHaveAccessibleName('Open project statistics: 0 completed today, 0 in progress');
  await expect(chart).toHaveAttribute('aria-label', 'Tickets completed over the last 7 days: 0, 0, 0, 0, 0, 0, 0');
  releaseOther();
  await expect(summary).toHaveAccessibleName('Open project statistics: 1 completed today, 1 in progress');
  await expect(chart).toHaveAttribute('aria-label', 'Tickets completed over the last 7 days: 0, 0, 0, 0, 1, 0, 1');
  await page.getByRole('tab', { name: 'hotsheet2' }).click();
  await expect(summary).toHaveAccessibleName('Open project statistics: 2 completed today, 4 in progress');
  await expect(chart).toHaveAttribute('aria-label', 'Tickets completed over the last 7 days: 0, 1, 0, 2, 0, 1, 2');
  await expect(page.locator('[data-ticket-slug="HS2-DEMO1"]')).toBeVisible();
  await expect(page.locator('[data-ticket-slug^="HS2-OTHER"]')).toHaveCount(0);
  await page.locator('[data-ticket-slug="HS2-DEMO1"]').click();
  await expect(page.locator('[data-component="ticket-reader"][aria-hidden="true"]')).toBeHidden();
  await expect(summary).toHaveAccessibleName('Open project statistics: 2 completed today, 4 in progress');
  await page.getByRole('button', { name: 'New ticket…' }).click();
  await page.getByRole('dialog', { name: 'Create ticket' }).getByRole('button', { name: 'Cancel' }).click();
  await expect(page.locator('[data-dialog-component="quick-ticket-composer"]')).toBeHidden();
  await expect(summary).toHaveAccessibleName('Open project statistics: 2 completed today, 4 in progress');
  await waitForSettledMotion(page);
  await page.screenshot({ path: 'target/visual-captures/hs2-brdmbb-project-stats-wide.png', fullPage: true });
  await page.setViewportSize({ width: 1024, height: 600 });
  await waitForSettledMotion(page);
  await page.screenshot({ path: 'target/visual-captures/hs2-brdmbb-project-stats-narrow.png', fullPage: true });
});

test('an obsolete background count snapshot cannot overwrite a project after an activation round trip', async ({
  page,
}) => {
  let demoPoll: import('@playwright/test').Route | undefined,
    staleTickets: import('@playwright/test').Route | undefined,
    finalTickets: import('@playwright/test').Route | undefined;
  let demoTicketRequests = 0;
  const counts = (started: number, completed: number, trend: number[]) => ({
    total: started + 1,
    queued: started + 1,
    backlog: 0,
    archive: 0,
    open: started + 1,
    up_next: 0,
    active: 0,
    started,
    completed_today: completed,
    completion_trend: trend,
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname,
      other = path.includes('other-checkout');
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) {
      const root = request.postDataJSON().root as string;
      return route.fulfill({
        status: 201,
        json: root === '/work/other' ? project('other-checkout', root) : project('demo-checkout', root),
      });
    }
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: '/work/other' } });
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
    if (path.endsWith('/tickets')) {
      if (other)
        return route.fulfill({
          json: {
            items: [ticket('HS2-OTHER', 'started')],
            counts: counts(1, 1, [0, 0, 0, 0, 0, 0, 1]),
          },
        });
      demoTicketRequests += 1;
      if (demoTicketRequests === 2) {
        staleTickets = route;
        return;
      }
      if (demoTicketRequests === 4) {
        finalTickets = route;
        return;
      }
      const fresh = demoTicketRequests >= 3;
      return route.fulfill({
        json: {
          items: [ticket('HS2-DEMO', 'started')],
          counts: fresh ? counts(7, 3, [0, 1, 0, 1, 0, 2, 3]) : counts(4, 2, [0, 0, 1, 0, 1, 0, 2]),
        },
      });
    }
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/ws/poll')) {
      if (url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      if (!other && !demoPoll) {
        demoPoll = route;
        return;
      }
      return;
    }
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  await routeAllFeaturesOn(page);
  await page.goto('/');
  await page.getByRole('button', { name: 'Open Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await page.locator('input[name="project-root"]').evaluate((node: HTMLElement & { value: string }, value) => {
    node.value = value;
  }, '/work/hotsheet2');
  await page.getByRole('button', { name: 'Open Project', exact: true }).last().click();
  await page.getByRole('button', { name: 'Add Project' }).click();
  await page.getByRole('button', { name: 'Local Project' }).click();
  await expect(page.getByRole('tab', { name: 'other' })).toHaveAttribute('aria-selected', 'true');
  await expect.poll(() => Boolean(demoPoll)).toBe(true);
  await demoPoll!.fulfill({
    json: {
      cursor: 2,
      events: [ticketChangeEvent('changed', { connection_id: 'git-local', native_id: 'HS2-DEMO', slug: 'HS2-DEMO' })],
      overflow: false,
    },
  });
  await expect.poll(() => Boolean(staleTickets)).toBe(true);
  const summary = page.locator('#app-left-rail [data-component="project-summary"]');
  await page.getByRole('tab', { name: 'hotsheet2' }).click();
  await expect(summary).toHaveAccessibleName('Open project statistics: 3 completed today, 7 in progress');
  await page.getByRole('tab', { name: 'other' }).click();
  await staleTickets!.fulfill({
    json: {
      items: [ticket('HS2-DEMO', 'started')],
      counts: counts(4, 2, [0, 0, 1, 0, 1, 0, 2]),
    },
  });
  await page.getByRole('tab', { name: 'hotsheet2' }).click();
  await expect.poll(() => Boolean(finalTickets)).toBe(true);
  await expect(summary).toHaveAccessibleName('Open project statistics: 3 completed today, 7 in progress');
  await expect(summary.getByRole('img')).toHaveAttribute(
    'aria-label',
    'Tickets completed over the last 7 days: 0, 1, 0, 1, 0, 2, 3',
  );
  await page.screenshot({ path: 'target/visual-captures/hs2-brdmbb-stale-background-wide.png', fullPage: true });
  await page.setViewportSize({ width: 1024, height: 600 });
  await waitForSettledMotion(page);
  await page.screenshot({ path: 'target/visual-captures/hs2-brdmbb-stale-background-narrow.png', fullPage: true });
  await finalTickets!.fulfill({
    json: {
      items: [ticket('HS2-DEMO', 'started')],
      counts: counts(7, 3, [0, 1, 0, 1, 0, 2, 3]),
    },
  });
});

test('keeps the authoritative completion trend after a local delete drops the counts snapshot (HS2-BRDMBB)', async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  // The completed-today count and 7-day trend include archived-completed history that is NOT in the loaded
  // queue rows, so re-deriving them from the partial rows after a local mutation would be wrong.
  let rows = [
    ticket('HS2-S1', 'started'),
    ticket('HS2-S2', 'started'),
    ticket('HS2-S3', 'started'),
    ticket('HS2-S4', 'started'),
    ticket('HS2-DEL', 'not_started'),
  ];
  const counts = {
    total: 8,
    queued: 5,
    backlog: 0,
    archive: 3,
    trash: 0,
    open: 5,
    up_next: 0,
    active: 0,
    started: 4,
    completed_today: 2,
    completion_trend: [0, 1, 0, 2, 0, 1, 2],
  };
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname;
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path))
      return route.fulfill({ status: 201, json: project('demo-checkout', request.postDataJSON().root as string) });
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
    if (path.endsWith('/batch') && request.method() === 'POST') {
      const updates = request.postDataJSON().updates as Array<{ id: string } & Record<string, unknown>>;
      rows = rows.map((item) => {
        const u = updates.find((v) => v.id === item.qualified_id);
        return u ? { ...item, ...u, id: item.id } : item;
      });
      const changed = updates.map((u) => {
        const t = rows.find((item) => item.qualified_id === u.id)!;
        return {
          store: 'git-local',
          ...t,
          details: '',
          blocked_reason: null,
          notes: [],
          attachments: [],
          concurrency_token: `next-${t.id}`,
        };
      });
      return route.fulfill({ json: changed });
    }
    if (path.endsWith('/tickets') && request.method() === 'GET')
      return route.fulfill({ json: { items: rows.filter((item) => item.status !== 'deleted'), counts } });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    if (path.endsWith('/ws/poll'))
      return route.fulfill({
        json: { cursor: Number(url.searchParams.get('since') ?? 0), events: [], overflow: false },
      });
    if (
      path.endsWith('/terminals') ||
      path.endsWith('/connections') ||
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  await routeAllFeaturesOn(page);
  await page.goto('/');
  await openMockedProject(page);
  const summary = page.locator('#app-left-rail [data-component="project-summary"]'),
    chart = summary.getByRole('img');
  await expect(summary).toHaveAccessibleName('Open project statistics: 2 completed today, 4 in progress');
  await expect(chart).toHaveAttribute('aria-label', 'Tickets completed over the last 7 days: 0, 1, 0, 2, 0, 1, 2');
  const del = page.locator('[data-component="summary-row"][data-ticket-slug="HS2-DEL"]');
  await del.click();
  await del.click({ button: 'right' });
  await page.locator('[data-context-menu="ticket"]').locator('[data-context-action="Delete ticket"]').click();
  await page
    .locator('[data-dialog-component="bulk-delete-dialog"]')
    .getByRole('button', { name: 'Delete 1 ticket' })
    .click();
  await expect(del).toHaveCount(0);
  // The authoritative completion trend and completed-today must persist through the local delete (HS2-BRDMBB).
  await expect(summary).toHaveAccessibleName('Open project statistics: 2 completed today, 4 in progress');
  await expect(chart).toHaveAttribute('aria-label', 'Tickets completed over the last 7 days: 0, 1, 0, 2, 0, 1, 2');
});
