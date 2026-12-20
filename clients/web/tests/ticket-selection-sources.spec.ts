import { expect, type Page, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { openMockedProject, ticketListLoaded } from './open-mocked-project';
import { mockProjectChannels } from './project-channels-fixture';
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
  title: string;
  status: string;
  up_next?: boolean;
  details?: string;
  attachments?: Array<{ id: string; filename: string; created_at: string }>;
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
  up_next: item.up_next ?? false,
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
  details: item.details ?? '',
  blocked_reason: null,
  notes: [],
  attachments: item.attachments ?? [],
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
  /** Single-ticket updates as `[qualified id, patch]` (HS2-1QXSGE). */
  patches: Array<[string, Record<string, unknown>]>;
  /** Attachment uploads as `[ticket path segment, filename]` (HS2-RCPSV6). */
  uploads: Array<[string, string]>;
  /** Attachment host actions as `ticket path segment/attachment path` (HS2-RCPSV6). */
  actions: string[];
  /** The ticket path segment of every attachment media request (HS2-RCPSV6). */
  media: string[];
}

async function installSources(page: Page, rows: Fixture[]): Promise<Recorded> {
  const recorded: Recorded = { details: [], batches: [], patches: [], uploads: [], actions: [], media: [] };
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
      const items = rows.filter((item) => item.status !== 'archive').map(wire);
      return route.fulfill({ json: { items, counts: counts(items.length) } });
    }
    if (path.endsWith('/batch') && method === 'POST') {
      const body = request.postDataJSON() as { updates: Array<{ id: string; status?: string }> };
      recorded.batches.push(body.updates);
      const updated = body.updates.map((update) => {
        const index = rows.findIndex((item) => qualified(item) === update.id),
          item = defined(rows[index]);
        if (update.status) item.status = update.status;
        return full(item, index);
      });
      return route.fulfill({ json: updated });
    }
    const attachment = /\/tickets\/([^/]+)\/attachments(?:\/(.+))?$/.exec(path);
    if (attachment) {
      const key = decodeURIComponent(defined(attachment[1])),
        rest = attachment[2] ? decodeURIComponent(attachment[2]) : '';
      if (method === 'POST' && rest.endsWith('/action')) {
        recorded.actions.push(`${key}/${rest.slice(0, -'/action'.length)}`);
        return route.fulfill({ json: { path: '/work/synthetic/attachment' } });
      }
      if (method === 'POST' && !rest) {
        const index = rows.findIndex((item) => qualified(item) === key),
          filename = decodeURIComponent(request.headers()['x-hotsheet-filename'] ?? 'attachment');
        recorded.uploads.push([key, filename]);
        if (index < 0) return route.fulfill({ status: 409, json: { error: `ticket ${key} is ambiguous` } });
        const item = defined(rows[index]);
        item.attachments = [
          ...(item.attachments ?? []),
          { id: `UP-${item.id}-${filename}`, filename, created_at: '2026-09-14T01:00:00Z' },
        ];
        return route.fulfill({ status: 201, json: full(item, index) });
      }
      if (method === 'GET') {
        recorded.media.push(key);
        // The server cannot pick between two sources for a shared slug.
        if (!rows.some((item) => qualified(item) === key))
          return route.fulfill({ status: 409, json: { error: `ticket ${key} is ambiguous` } });
        return route.fulfill({
          contentType: 'image/svg+xml',
          body: '<svg xmlns="http://www.w3.org/2000/svg" width="320" height="180"><rect width="320" height="180" fill="#2d73da"/></svg>',
        });
      }
    }
    const detail = /\/tickets\/([^/]+)$/.exec(path)?.[1];
    if (detail && method === 'PATCH') {
      const key = decodeURIComponent(detail),
        index = rows.findIndex((item) => qualified(item) === key),
        patch = request.postDataJSON() as Record<string, unknown>;
      // The actor and concurrency token are transport detail; the test compares the edited fields.
      delete patch.actor;
      delete patch.expected_token;
      recorded.patches.push([key, patch]);
      const item = defined(rows[index]);
      if (typeof patch.title === 'string') item.title = patch.title;
      if (typeof patch.status === 'string') item.status = patch.status;
      if (typeof patch.up_next === 'boolean') item.up_next = patch.up_next;
      return route.fulfill({ json: full(item, index) });
    }
    if (detail && method === 'GET') {
      const key = decodeURIComponent(detail),
        index = rows.findIndex((item) => qualified(item) === key);
      if (index >= 0) {
        recorded.details.push(key);
        return route.fulfill({ json: full(defined(rows[index]), index) });
      }
    }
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
  expect(recorded.batches[0]?.map((update) => update.id).sort()).toEqual(['alpha:8', 'beta:7']);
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
  expect(recorded.batches[0]?.map((update) => update.id)).toEqual(['beta:7']);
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

// HS2-1QXSGE: single-ticket edits, undo history, the Up Next star and a one-card board drop key the
// ticket by its source-qualified id, so they never patch (or optimistically touch) the sibling source.
test('edits, stars and undoes only the chosen source of a shared slug (HS2-1QXSGE)', async ({ page }) => {
  const rows = fixtures(),
    recorded = await open(page, rows);
  const star = (key: string) => rowFor(page, key).locator('[data-action="toggle-row-up-next"]');

  // The Beta row's star toggles Beta alone; Alpha's same-slug row keeps its unstarred star.
  await star('beta:7').click();
  await expect.poll(() => recorded.patches).toEqual([['beta:7', { up_next: true }]]);
  await expect(star('beta:7')).toHaveAttribute('aria-label', 'Remove from Up Next');
  await expect(star('alpha:7')).toHaveAttribute('aria-label', 'Add to Up Next');

  // Undo reverts the ticket it recorded, Beta, and redo reapplies it there.
  await page.keyboard.press('ControlOrMeta+z');
  await expect.poll(() => recorded.patches.at(-1)).toEqual(['beta:7', { up_next: false }]);
  await expect(star('beta:7')).toHaveAttribute('aria-label', 'Add to Up Next');
  await page.keyboard.press('ControlOrMeta+Shift+z');
  await expect.poll(() => recorded.patches.at(-1)).toEqual(['beta:7', { up_next: true }]);
  await expect(star('beta:7')).toHaveAttribute('aria-label', 'Remove from Up Next');
  await expect(star('alpha:7')).toHaveAttribute('aria-label', 'Add to Up Next');
  expect(recorded.patches.filter(([key]) => key !== 'beta:7')).toEqual([]);

  // Editing the selected Beta ticket's title writes Beta and redraws only Beta's row.
  await rowFor(page, 'beta:7').click();
  await expectSelected(page, ['beta:7']);
  const heading = page.locator('#app-right-rail [data-action="edit-ticket-title"]');
  await expect(heading).toHaveText('Beta shared');
  await heading.dblclick();
  const field = page.locator('#app-right-rail textarea[name="ticket-title"]');
  await field.fill('Beta renamed');
  await field.press('Enter');
  await expect.poll(() => recorded.patches.at(-1)).toEqual(['beta:7', { title: 'Beta renamed' }]);
  await expect(rowFor(page, 'beta:7')).toContainText('Beta renamed');
  await expect(rowFor(page, 'alpha:7')).toContainText('Alpha shared');
  expect(recorded.patches.filter(([key]) => key !== 'beta:7')).toEqual([]);
  expect(rows.find((item) => item.id === 'alpha-7')).toMatchObject({ title: 'Alpha shared' });
});

test('a one-card board drop changes only the dragged source of a shared slug (HS2-1QXSGE)', async ({ page }) => {
  const rows = fixtures(),
    recorded = await open(page, rows);
  const control = page.getByRole('button', { name: 'Columns View', exact: true });
  await control.click();
  await expect(control).toHaveAttribute('data-selected', 'true');
  const board = page.locator('[data-component="ticket-board"]'),
    card = board.locator('[data-action="select-ticket-row"][data-ticket-key="beta:7"]'),
    started = board.locator('[data-column-id="started"]');
  await expect(card).toBeVisible();
  await expect(board.locator('[data-action="select-ticket-row"][data-ticket-key="alpha:7"]')).toBeVisible();
  await waitForSettledMotion(page);
  const from = (await card.boundingBox())!,
    to = (await started.boundingBox())!;
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2 + 12, from.y + from.height / 2 + 12, { steps: 4 });
  await page.mouse.move(to.x + to.width / 2, to.y + Math.min(to.height / 2, 24), { steps: 12 });
  // A real pointer keeps reporting dragover while it rests on the target.
  await page.mouse.move(to.x + to.width / 2 + 2, to.y + Math.min(to.height / 2, 24) + 1, { steps: 2 });
  await page.mouse.up();
  await expect.poll(() => recorded.patches).toEqual([['beta:7', { status: 'started' }]]);
  expect(recorded.batches).toEqual([]);
  await expect(started.locator('[data-ticket-key="beta:7"]')).toBeVisible();
  await expect(board.locator('[data-column-id="not-started"] [data-ticket-key="alpha:7"]')).toBeVisible();
  expect(rows.find((item) => item.id === 'alpha-7')?.status).toBe('not_started');
});

// HS2-XQH0MD: presentation-only DOM reads (row motion, focus return after the reader closes, and the
// expanded state of a long title) match rows by `data-ticket-key`, so a same-slug sibling is untouched.
test('a cross-column move animates and hides only the moved source of a shared slug (HS2-XQH0MD)', async ({ page }) => {
  await open(page, fixtures());
  const control = page.getByRole('button', { name: 'Columns View', exact: true });
  await control.click();
  await expect(control).toHaveAttribute('data-selected', 'true');
  const board = page.locator('[data-component="ticket-board"]'),
    card = board.locator('[data-action="select-ticket-row"][data-ticket-key="beta:7"]'),
    started = board.locator('[data-column-id="started"]');
  await expect(card).toBeVisible();
  await waitForSettledMotion(page);
  // Record every motion ghost and hide rule, and whether Alpha's same-slug row was ever hidden.
  await page.evaluate(() => {
    const seen = { ghosts: [] as string[], hideRules: [] as string[], alphaHidden: false };
    (window as unknown as { hs2Xqh0md: typeof seen }).hs2Xqh0md = seen;
    const check = () => {
      const alpha = document
        .querySelector('[data-component="summary-row"][data-ticket-key="alpha:7"]')
        ?.closest('[data-component="ticket-list-row-container"]');
      if (alpha && getComputedStyle(alpha).visibility === 'hidden') seen.alphaHidden = true;
    };
    new MutationObserver((records) => {
      for (const record of records)
        for (const node of record.addedNodes) {
          if (!(node instanceof HTMLElement)) continue;
          for (const ghost of [node, ...node.querySelectorAll<HTMLElement>('[data-ticket-motion-ghost]')])
            if (ghost.dataset.ticketMotionGhost)
              seen.ghosts.push(
                `${ghost.dataset.ticketMotionGhost}:${ghost.dataset.ticketMotionKey}:${ghost.dataset.ticketMotionSlug}`,
              );
          if (node.dataset.ticketMotionHide !== undefined) seen.hideRules.push(node.textContent);
        }
      check();
    }).observe(document, { childList: true, subtree: true, attributes: true });
  });
  const from = (await card.boundingBox())!,
    to = (await started.boundingBox())!;
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2);
  await page.mouse.down();
  await page.mouse.move(from.x + from.width / 2 + 12, from.y + from.height / 2 + 12, { steps: 4 });
  await page.mouse.move(to.x + to.width / 2, to.y + Math.min(to.height / 2, 24), { steps: 12 });
  await page.mouse.move(to.x + to.width / 2 + 2, to.y + Math.min(to.height / 2, 24) + 1, { steps: 2 });
  await page.mouse.up();
  await expect(started.locator('[data-ticket-key="beta:7"]')).toBeVisible();
  await waitForSettledMotion(page);
  const seen = await page.evaluate(
    () =>
      (window as unknown as { hs2Xqh0md: { ghosts: string[]; hideRules: string[]; alphaHidden: boolean } }).hs2Xqh0md,
  );
  expect(seen.ghosts).toContain('move:beta:7:HS2-SHARED');
  expect(seen.ghosts.filter((ghost) => ghost.includes('alpha:7'))).toEqual([]);
  expect(seen.hideRules.length).toBeGreaterThan(0);
  for (const rule of seen.hideRules) {
    // CSS.escape writes the key's colon as `\:`.
    expect(rule).toContain(String.raw`[data-ticket-key="beta\:7"]`);
    expect(rule).not.toContain('HS2-SHARED');
  }
  expect(seen.alphaHidden).toBe(false);
  await expect(board.locator('[data-ticket-key="alpha:7"]')).toBeVisible();
});

test('closing the reader returns focus to the row of the same source (HS2-XQH0MD)', async ({ page }) => {
  await open(page, fixtures());
  await rowFor(page, 'beta:7').dblclick();
  const reader = page.locator('[data-component="ticket-reader"][data-reader-active="true"]');
  await expect(reader.getByText('Beta shared').first()).toBeVisible();
  // The row redraws while the reader is open, so the opener is gone and focus falls back to the
  // closed ticket's row: Beta's, not Alpha's row drawn first with the same slug.
  await page.evaluate(() => {
    const row = document.querySelector('[data-action="select-ticket-row"][data-ticket-key="beta:7"]')!;
    row.replaceWith(row.cloneNode(true));
  });
  await reader.locator('[data-action="close-ticket-reader"]').first().click();
  await expect(reader).toHaveCount(0);
  await expect(rowFor(page, 'beta:7')).toBeFocused();
  await expect(rowFor(page, 'alpha:7')).not.toBeFocused();
});

test('a long title stays expanded only for the source that expanded it (HS2-XQH0MD)', async ({ page }) => {
  await open(page, fixtures());
  const disclosure = page.locator('#app-right-rail [data-ticket-title-disclosure]');
  await rowFor(page, 'beta:7').click();
  await expect(disclosure).toHaveAttribute('data-ticket-key', 'beta:7');
  await expect(disclosure).toHaveAttribute('data-title-expanded', 'false');
  // The toggle shows only at phone width; the delegate is the same at every width.
  await disclosure.locator('[data-action="toggle-ticket-title"]').dispatchEvent('click');
  await expect(disclosure).toHaveAttribute('data-title-expanded', 'true');
  await rowFor(page, 'alpha:7').click();
  await expect(disclosure).toHaveAttribute('data-ticket-key', 'alpha:7');
  await expect(disclosure).toHaveAttribute('data-title-expanded', 'false');
  await rowFor(page, 'beta:7').click();
  await expect(disclosure).toHaveAttribute('data-ticket-key', 'beta:7');
  await expect(disclosure).toHaveAttribute('data-title-expanded', 'true');
});

// HS2-RCPSV6: attachment links, images, menus and adds route by the source-qualified id. A shared slug's
// own references name its source in URLs (the server rejects the ambiguous slug), and a cross-ticket
// reference to a shared slug follows the referencing ticket's own source. All data is synthetic.
const attachmentFixtures = (): Fixture[] => {
  const rows = fixtures(),
    at = '2026-09-14T00:30:00Z';
  defined(rows[0]).attachments = [{ id: 'A-ALPHA', filename: 'evidence.svg', created_at: at }];
  defined(rows[0]).details = 'Alpha evidence: attachment:evidence.svg';
  defined(rows[1]).attachments = [{ id: 'A-BETA', filename: 'evidence.svg', created_at: at }];
  defined(rows[1]).details = 'Beta evidence: attachment:evidence.svg\n\nBeta log: `attachment:run.log`';
  rows.push({
    connection: 'beta',
    native: '9',
    id: 'beta-9',
    slug: 'HS2-BETAONLY',
    title: 'Beta cross reference',
    status: 'not_started',
    details: 'Shared log: `attachment:[HS2-SHARED]run.log`',
  });
  return rows;
};
const railDetails = (page: Page) => page.locator('#app-right-rail .ticket-info-panel__details-surface');

test("a shared slug's attachment links and images name only its own source (HS2-RCPSV6)", async ({ page }) => {
  const recorded = await open(page, attachmentFixtures());
  await rowFor(page, 'beta:7').click();
  await expectSelected(page, ['beta:7']);
  const details = railDetails(page);
  await expect(details).toContainText('Beta evidence');
  // The image and the link name Beta's ticket by its qualified id, never the shared slug.
  const image = details.getByRole('button', { name: 'Open evidence.svg in image gallery' });
  await expect(image).toHaveAttribute('data-attachment-url', /\/tickets\/beta%3A7\/attachments\/A-BETA$/);
  await expect(image).toHaveAttribute('data-attachment-ticket', 'beta:7');
  const log = details.getByRole('link', { name: 'run.log' });
  await expect(log).toHaveAttribute('href', /\/tickets\/beta%3A7\/attachments\/by-name\/run\.log$/);
  await expect.poll(() => recorded.media).toContain('beta:7');
  // Following the link opens Beta's file.
  await log.click();
  await expect.poll(() => recorded.actions).toEqual(['beta:7/by-name/run.log']);
  // The image opens in the gallery as Beta's attachment.
  await image.click();
  const gallery = page.locator('[data-component="attachment-gallery"]');
  await expect(gallery.locator('img').first()).toHaveAttribute('src', /\/tickets\/beta%3A7\/attachments\/A-BETA/);
  await page.keyboard.press('Escape');
  await expect(gallery).toHaveCount(0);

  // Alpha's same-slug ticket renders its own source in turn.
  await rowFor(page, 'alpha:7').click();
  await expectSelected(page, ['alpha:7']);
  await expect(details).toContainText('Alpha evidence');
  await expect(details.getByRole('button', { name: 'Open evidence.svg in image gallery' })).toHaveAttribute(
    'data-attachment-url',
    /\/tickets\/alpha%3A7\/attachments\/A-ALPHA$/,
  );
  await expect.poll(() => recorded.media).toContain('alpha:7');
  expect(recorded.media.filter((key) => key === 'HS2-SHARED')).toEqual([]);
});

test("a cross-ticket attachment reference to a shared slug follows the referencing ticket's source (HS2-RCPSV6)", async ({
  page,
}) => {
  const recorded = await open(page, attachmentFixtures());
  await rowFor(page, 'beta:9').click();
  await expectSelected(page, ['beta:9']);
  const log = railDetails(page).getByRole('link', { name: 'run.log' });
  await expect(log).toHaveAttribute('href', /\/tickets\/beta%3A7\/attachments\/by-name\/run\.log$/);
  await log.click();
  await expect.poll(() => recorded.actions).toEqual(['beta:7/by-name/run.log']);
});

test('adding an attachment to a shared slug uploads to the chosen source only (HS2-RCPSV6)', async ({ page }) => {
  const rows = attachmentFixtures(),
    recorded = await open(page, rows);
  await rowFor(page, 'beta:7').click();
  await expectSelected(page, ['beta:7']);
  // Browse into the selected Beta ticket's attachments.
  await page
    .locator('#app-right-rail')
    .getByRole('tab', { name: /Attachments/ })
    .click();
  await page
    .locator('#app-right-rail input[type="file"][name="ticket-attachments"]')
    .first()
    .setInputFiles({ name: 'browsed.txt', mimeType: 'text/plain', buffer: Buffer.from('synthetic') });
  await expect.poll(() => recorded.uploads).toEqual([['beta:7', 'browsed.txt']]);

  // Files dropped on a row attach to that row's own ticket: Beta's row adds to Beta, while Alpha's
  // same-slug row (not the selection) adds nothing.
  const drop = async (key: string, name: string) => {
    const transfer = await page.evaluateHandle((filename) => {
      const data = new DataTransfer();
      data.items.add(new File(['synthetic'], filename, { type: 'text/plain' }));
      return data;
    }, name);
    await rowFor(page, key).dispatchEvent('drop', { dataTransfer: transfer });
  };
  await drop('alpha:7', 'alpha-drop.txt');
  await drop('beta:7', 'beta-drop.txt');
  await expect
    .poll(() => recorded.uploads)
    .toEqual([
      ['beta:7', 'browsed.txt'],
      ['beta:7', 'beta-drop.txt'],
    ]);
  expect(rows.find((item) => item.id === 'alpha-7')?.attachments?.map((item) => item.filename)).toEqual([
    'evidence.svg',
  ]);
  expect(rows.find((item) => item.id === 'beta-7')?.attachments?.map((item) => item.filename)).toEqual([
    'evidence.svg',
    'browsed.txt',
    'beta-drop.txt',
  ]);
});
