import { expect, type Page, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';
import { mockProjectChannels } from './project-channels-fixture';

// HS2-DX9X13: reselecting a recently viewed ticket shows it from the cache and reads it again in the
// background. If the user saved a change while that read was out, the read could answer with the copy
// from before the save; showing it put the old value back in the inspector and the old concurrency
// token in place, so the next edit was refused as stale.

const loadedInspector = (name: string) =>
  '[data-component="ticket-inspector-body"]:not([data-content-loading]) ' +
  `[data-component="ticket-info-panel"]:not([data-placeholder]) [name="${name}"]`;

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
const row = (id: string, title: string) => ({
  connection_id: 'git-local',
  native_id: id,
  qualified_id: `git-local:${id}`,
  id,
  slug: `HS2-RACE${id}`,
  title,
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
});

async function mockRace(page: Page) {
  const rows = { '01': row('01', 'First race ticket'), '02': row('02', 'Second race ticket') };
  const tokens: Record<string, string> = { '01': 'T0', '02': 'T0' };
  const patches: Array<{ expected_token?: string }> = [];
  let reads01 = 0,
    heldArrived = false,
    release!: () => void;
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  const full = (id: '01' | '02') => ({
    store: 'git-local',
    ...rows[id],
    details: '',
    blocked_reason: null,
    notes: [],
    attachments: [],
    concurrency_token: tokens[id],
  });
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname.replace(/\/tickets\/git-local%3A(?=[^/]+)/i, '/tickets/'),
      method = request.method(),
      single = /\/tickets\/(0[12])$/.exec(path);
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: [
          {
            connection_id: 'git-local',
            provider: 'git',
            display_name: 'Hot Sheet Git',
            locator: '/tickets',
            default: true,
            capabilities: { create: true, update: true, close: true, notes: true, up_next: true, query_fields: [] },
          },
        ],
      });
    if (single && method === 'GET') {
      const id = single[1] as '01' | '02';
      if (id === '01' && ++reads01 === 2) {
        // The reselection's background read: answered with the copy from before the save.
        const before = full('01');
        heldArrived = true;
        await released;
        return route.fulfill({ json: before });
      }
      return route.fulfill({ json: full(id) });
    }
    if (single && method === 'PATCH') {
      const id = single[1] as '01' | '02',
        body = request.postDataJSON() as Record<string, unknown> & { expected_token?: string };
      patches.push(body);
      if (body.expected_token && body.expected_token !== tokens[id])
        return route.fulfill({
          status: 409,
          json: { error: `ticket '${rows[id].slug}' changed since it was read`, code: 'ticket_changed' },
        });
      const patch: Record<string, unknown> = { ...body };
      delete patch.expected_token;
      rows[id] = { ...rows[id], ...patch, updated_at: `2026-09-15T00:0${String(patches.length)}:00Z` };
      tokens[id] = `T${String(patches.length)}`;
      return route.fulfill({ json: full(id) });
    }
    if (path.endsWith('/tickets') && method === 'GET')
      return route.fulfill({
        json: {
          items: Object.values(rows),
          counts: {
            total: 2,
            queued: 2,
            backlog: 0,
            archive: 0,
            open: 2,
            up_next: 0,
            active: 2,
            started: 2,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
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
  // HS2-SEZK6F: the project's change events arrive on its mocked channels.
  await mockProjectChannels(page, { project: 'demo' });
  return { patches, release, heldArrived: () => heldArrived, reads01: () => reads01 };
}

async function select(page: Page, slug: string) {
  const target = page.locator(`[data-action="select-ticket-row"][data-ticket-slug="${slug}"]`);
  await expect(async () => {
    await target.click();
    await expect(target).toHaveAttribute('aria-selected', 'true', { timeout: 2_000 });
  }).toPass();
}

async function choose(page: Page, name: string, value: string) {
  await page.locator(loadedInspector(name)).evaluate((node: HTMLElement & { value: string }, next) => {
    node.value = next;
    node.dispatchEvent(new Event('change', { bubbles: true }));
  }, value);
}

test('HS2-DX9X13 a background read that raced a save does not restore the pre-save values', async ({ page }) => {
  const mock = await mockRace(page);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/');
  await openMockedProject(page);
  await select(page, 'HS2-RACE01');
  await expect(page.locator(loadedInspector('inspector-priority'))).toHaveJSProperty('value', 'default');
  await select(page, 'HS2-RACE02');
  await expect(page.locator('[data-component="ticket-inspector-header"][data-ticket-slug="HS2-RACE02"]')).toBeVisible();
  // Reselecting shows the cached copy at once; its background read is held with the pre-save copy.
  await select(page, 'HS2-RACE01');
  await expect.poll(mock.heldArrived).toBe(true);
  const priority = page.locator(loadedInspector('inspector-priority'));
  await choose(page, 'inspector-priority', 'high');
  await expect.poll(() => mock.patches.length).toBe(1);
  expect(mock.patches[0]?.expected_token).toBe('T0');
  const heldAnswer = page.waitForResponse(
    (response) =>
      response.request().method() === 'GET' && /\/tickets\/git-local%3A01$/i.test(new URL(response.url()).pathname),
  );
  mock.release();
  await heldAnswer;
  // The stale answer is dropped and the ticket is read again after the save.
  await expect(priority).toHaveJSProperty('value', 'high');
  await expect.poll(mock.reads01).toBe(3);
  // The next edit is based on the saved token, so it is not refused as stale.
  await choose(page, 'inspector-category', 'bug');
  await expect.poll(() => mock.patches.length).toBe(2);
  expect(mock.patches[1]?.expected_token).toBe('T1');
  await expect(priority).toHaveJSProperty('value', 'high');
  await expect(page.locator(loadedInspector('inspector-category'))).toHaveJSProperty('value', 'bug');
  await expect(page.locator('[data-component="ticket-field-conflict"]')).toHaveCount(0);
});
