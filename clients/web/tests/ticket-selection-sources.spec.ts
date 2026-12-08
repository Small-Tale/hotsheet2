import { expect, type Page, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { openMockedProject, ticketListLoaded } from './open-mocked-project';
import { waitForSettledMotion } from './settled-motion';

// HS2-0SB96H: two linked sources share a native id and a slug. List selection, bulk and context-menu
// actions, and a reload's restore key the rows by their source-qualified id, so a sibling source's
// same-slug ticket is never selected or changed. All data is synthetic.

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
const SESSION_KEY = 'hotsheet.workspace.project-session.v1.demo';

interface Fixture {
  readonly connection: 'alpha' | 'beta';
  readonly native: string;
  readonly id: string;
  readonly slug: string;
  readonly title: string;
  status: string;
}
const fixtures = (): Fixture[] => [
  { connection: 'alpha', native: '7', id: 'alpha-7', slug: 'HS2-SHARED', title: 'Alpha shared', status: 'not_started' },
  { connection: 'beta', native: '7', id: 'beta-7', slug: 'HS2-SHARED', title: 'Beta shared', status: 'not_started' },
  { connection: 'alpha', native: '8', id: 'alpha-8', slug: 'HS2-OTHER', title: 'Alpha other', status: 'not_started' },
];
const qualified = (item: Fixture) => `${item.connection}:${item.native}`;
const wire = (item: Fixture, index: number) => ({
  connection_id: item.connection,
  native_id: item.native,
  qualified_id: qualified(item),
  id: item.id,
  slug: item.slug,
  title: item.title,
  category: 'feature',
  priority: 'default',
  status: item.status,
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-09-01T00:00:00Z',
  updated_at: `2026-09-14T00:00:${String(50 - index).padStart(2, '0')}Z`,
});
const full = (item: Fixture, index: number) => ({
  store: item.connection,
  ...wire(item, index),
  details: '',
  blocked_reason: null,
  notes: [],
  attachments: [],
  concurrency_token: `token-${item.id}`,
});
const counts = (open: number) => ({
  total: open,
  queued: open,
  backlog: 0,
  archive: 0,
  open,
  up_next: 0,
  active: open,
  started: 0,
  completed_today: 0,
  completion_trend: [0, 0, 0, 0, 0, 0, 0],
});

interface Recorded {
  details: string[];
  batches: Array<Array<{ id: string; status?: string }>>;
}

async function installSources(page: Page, rows: Fixture[]): Promise<Recorded> {
  const recorded: Recorded = { details: [], batches: [] };
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname,
      method = request.method();
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: project.root } });
    if (path.endsWith('/providers'))
      return route.fulfill({
        json: (['alpha', 'beta'] as const).map((connection) => ({
          connection_id: connection,
          provider: 'git',
          display_name: connection === 'alpha' ? 'Alpha tickets' : 'Beta tickets',
          locator: `/${connection}`,
          default: connection === 'alpha',
          capabilities,
        })),
      });
    if (path.endsWith('/tickets') && method === 'GET') {
      const items = rows.filter((item) => item.status === 'not_started').map(wire);
      return route.fulfill({ json: { items, counts: counts(items.length) } });
    }
    if (path.endsWith('/batch') && method === 'POST') {
      const body = request.postDataJSON() as { updates: Array<{ id: string; status?: string }> };
      recorded.batches.push(body.updates);
      const updated = body.updates.map((update) => {
        const index = rows.findIndex((item) => item.id === update.id),
          item = rows[index];
        if (update.status) item.status = update.status;
        return full(item, index);
      });
      return route.fulfill({ json: updated });
    }
    const detail = /\/tickets\/([^/]+)$/.exec(path)?.[1];
    if (detail && method === 'GET') {
      const key = decodeURIComponent(detail),
        index = rows.findIndex((item) => qualified(item) === key);
      if (index >= 0) {
        recorded.details.push(key);
        return route.fulfill({ json: full(rows[index], index) });
      }
    }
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
      path.endsWith('/commands') ||
      path.endsWith('/command-runs') ||
      path.endsWith('/views') ||
      path.endsWith('/corrupt-tickets')
    )
      return route.fulfill({ json: [] });
    return route.continue();
  });
  return recorded;
}

const rowFor = (page: Page, key: string) => page.locator(`[data-action="select-ticket-row"][data-ticket-key="${key}"]`);

/** Which drawn rows are selected, by key, in drawn order. */
async function expectSelected(page: Page, selected: string[]) {
  const rows = page.locator('[data-component="summary-row"][data-ticket-key]');
  await expect
    .poll(() =>
      rows.evaluateAll((elements) =>
        elements
          .filter((element) => element.getAttribute('aria-selected') === 'true')
          .map((element) => element.getAttribute('data-ticket-key')),
      ),
    )
    .toEqual(selected);
}

async function open(page: Page, rows: Fixture[]) {
  await page.setViewportSize({ width: 1280, height: 800 });
  const recorded = await installSources(page, rows);
  await page.goto('/');
  await openMockedProject(page);
  await expect(rowFor(page, 'alpha:7')).toBeVisible();
  await expect(rowFor(page, 'beta:7')).toBeVisible();
  await waitForSettledMotion(page);
  return recorded;
}

test('selects, bulk-archives, and menus only the chosen source of a shared slug (HS2-0SB96H)', async ({ page }) => {
  const rows = fixtures(),
    recorded = await open(page, rows);
  // Both sources draw a row for the same slug, each with its own key.
  await expect(page.locator('[data-action="select-ticket-row"][data-ticket-slug="HS2-SHARED"]')).toHaveCount(2);

  // A plain click on the Beta row selects and opens only Beta's ticket.
  await rowFor(page, 'beta:7').click();
  await expectSelected(page, ['beta:7']);
  await expect.poll(() => recorded.details).toContain('beta:7');
  expect(recorded.details).not.toContain('alpha:7');
  await expect(page.locator('#app-right-rail').getByText('Beta shared').first()).toBeVisible();

  // Cmd/Ctrl adds the other Alpha ticket; the Alpha sibling of the shared slug stays unselected.
  await rowFor(page, 'alpha:8').click({ modifiers: ['ControlOrMeta'] });
  await expectSelected(page, ['beta:7', 'alpha:8']);

  // Shift from the anchor ranges over drawn rows by key: Alpha's shared row sits between them.
  await rowFor(page, 'alpha:7').click();
  await expectSelected(page, ['alpha:7']);
  await rowFor(page, 'alpha:8').click({ modifiers: ['Shift'] });
  await expectSelected(page, ['alpha:7', 'beta:7', 'alpha:8']);

  // Back to Beta plus Alpha's other ticket, then archive them from the row context menu.
  await rowFor(page, 'beta:7').click();
  await rowFor(page, 'alpha:8').click({ modifiers: ['ControlOrMeta'] });
  await expectSelected(page, ['beta:7', 'alpha:8']);
  await rowFor(page, 'beta:7').click({ button: 'right' });
  const archive = page.locator('[data-context-menu="ticket"] [data-context-action="Archive ticket"]');
  await expect(archive).toBeVisible();
  await archive.click();
  await expect.poll(() => recorded.batches.length).toBe(1);
  expect(recorded.batches[0].map((update) => update.id).sort()).toEqual(['alpha-8', 'beta-7']);
  expect(rows.find((item) => item.id === 'alpha-7')?.status).toBe('not_started');
  await expect(rowFor(page, 'beta:7')).toHaveCount(0);
  await expect(rowFor(page, 'alpha:8')).toHaveCount(0);
  await expect(rowFor(page, 'alpha:7')).toBeVisible();
  await expectSelected(page, []);
});

test('a context menu on an unselected same-slug row targets only that source (HS2-0SB96H)', async ({ page }) => {
  const rows = fixtures(),
    recorded = await open(page, rows);
  await rowFor(page, 'alpha:7').click();
  await expectSelected(page, ['alpha:7']);
  // Right-clicking Beta's row selects it alone, and its menu acts on Beta only.
  await rowFor(page, 'beta:7').click({ button: 'right' });
  await expectSelected(page, ['beta:7']);
  await page.locator('[data-context-menu="ticket"] [data-context-action="Archive ticket"]').click();
  await expect.poll(() => recorded.batches.length).toBe(1);
  expect(recorded.batches[0].map((update) => update.id)).toEqual(['beta-7']);
  await expect(rowFor(page, 'beta:7')).toHaveCount(0);
  await expect(rowFor(page, 'alpha:7')).toBeVisible();
});

test('a reload restores the selection by key, and an old slug session only when unambiguous (HS2-0SB96H)', async ({
  page,
}) => {
  await open(page, fixtures());
  await rowFor(page, 'beta:7').click();
  await rowFor(page, 'alpha:8').click({ modifiers: ['ControlOrMeta'] });
  await expectSelected(page, ['beta:7', 'alpha:8']);
  await expect
    .poll(() =>
      page.evaluate(
        (key) =>
          (JSON.parse(localStorage.getItem(key) ?? 'null') as { selectedTicketKeys?: string[] } | null)
            ?.selectedTicketKeys,
        SESSION_KEY,
      ),
    )
    .toEqual(['beta:7', 'alpha:8']);
  let listed = ticketListLoaded(page);
  await page.reload();
  await listed;
  await expect(rowFor(page, 'beta:7')).toBeVisible();
  await expectSelected(page, ['beta:7', 'alpha:8']);

  // A session saved before keys holds slugs: the unique one restores, the shared one cannot say which.
  // Rewritten as the next document starts, after the unloading page has saved its own session.
  await page.addInitScript((key) => {
    if (sessionStorage.getItem('hs2-0sb96h-legacy')) return;
    sessionStorage.setItem('hs2-0sb96h-legacy', 'applied');
    const session = JSON.parse(localStorage.getItem(key)!) as Record<string, unknown>;
    delete session.selectedTicketKeys;
    session.selectedTicketSlugs = ['HS2-SHARED', 'HS2-OTHER'];
    localStorage.setItem(key, JSON.stringify(session));
  }, SESSION_KEY);
  listed = ticketListLoaded(page);
  await page.reload();
  await listed;
  await expect(rowFor(page, 'alpha:8')).toBeVisible();
  await expectSelected(page, ['alpha:8']);
});
