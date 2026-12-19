import { expect, type Page, type Route, test } from '@playwright/test';

import { defined } from '../src/test-defined';
import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';
import { ticketChangeEvent } from './server-event-fixtures';
import { waitForSettledMotion } from './settled-motion';

// HS2-98K3F2: the HS2-YAME3D anchor-pruning sequences (`pruneTicketSelection`, pinned in
// `src/components/ticket-selection.test.ts`) walked through the shipped ticket list. A live refresh
// arrives as a long-poll change event whose list read the test holds, so the Shift clicks around it
// run in a known order; a workspace search narrows the rows in the middle of a range.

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
/** Every fixture row's place in the newest-first list; N arrives between B and D. */
const ORDER = 'ABCNDE';
const row = (letter: string) => ({
  connection_id: 'git-local',
  native_id: letter,
  qualified_id: `git-local:${letter}`,
  id: letter,
  slug: `HS2-ROW${letter}`,
  title: `Row ${letter}`,
  category: 'feature',
  priority: 'default',
  status: 'started',
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-09-01T00:00:00Z',
  updated_at: `2026-09-14T00:00:${String(59 - ORDER.indexOf(letter)).padStart(2, '0')}Z`,
});
const counts = (open: number) => ({
  total: open,
  queued: open,
  backlog: 0,
  archive: 0,
  open,
  up_next: 0,
  active: open,
  started: open,
  completed_today: 0,
  completion_trend: [0, 0, 0, 0, 0, 0, 0],
});

interface ListFixture {
  /** The rows the next base-view list read answers with. */
  rows: string[];
  /** The rows a workspace search (`text` param) answers with. */
  searchRows: string[];
  /** When set, base-view list reads wait for it before answering. */
  hold?: Promise<void>;
  polls: Route[];
}

async function installList(page: Page, rows: string[]): Promise<ListFixture> {
  const fixture: ListFixture = { rows, searchRows: [], polls: [] };
  await page.route(appRequests, async (route) => {
    const request = route.request(),
      url = new URL(request.url()),
      path = url.pathname.replace(/\/tickets\/git-local%3A(?=[^/]+)/i, '/tickets/'),
      method = request.method();
    if (/^\/__hotsheet\/(?:remote\/)?projects\/open$/.test(path)) return route.fulfill({ status: 201, json: project });
    if (path === '/__hotsheet/folders/choose') return route.fulfill({ json: { path: project.root } });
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
    if (path.endsWith('/tickets') && method === 'GET') {
      if (url.searchParams.has('text')) {
        const items = fixture.searchRows.map(row);
        return route.fulfill({ json: { items, counts: counts(items.length) } });
      }
      // Read the rows when the held answer is released, as a server answers with its state then.
      if (fixture.hold) await fixture.hold;
      const items = fixture.rows.map(row);
      return route.fulfill({ json: { items, counts: counts(items.length) } });
    }
    const id = /\/tickets\/([A-Z])$/.exec(path)?.[1];
    if (id && method === 'GET')
      return route.fulfill({
        json: {
          store: 'git-local',
          ...row(id),
          details: '',
          blocked_reason: null,
          notes: [],
          attachments: [],
          concurrency_token: `token-${id}`,
        },
      });
    if (path.endsWith('/repository/status'))
      return route.fulfill({
        json: { branch: 'main', ahead: 0, behind: 0, staged: 0, unstaged: 0, untracked: 0, conflicted: 0, clean: true },
      });
    // The first poll (no cursor) establishes the cursor; later `since` polls wait for the test.
    if (path.endsWith('/ws/poll')) {
      if (url.searchParams.get('since') === null)
        return route.fulfill({ json: { cursor: 1, events: [], overflow: false } });
      fixture.polls.push(route);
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
  return fixture;
}

let cursor = 1;
/** Answer the waiting long poll with a change event, which refreshes the open view. */
async function deliverChange(fixture: ListFixture, letter: string) {
  await expect.poll(() => fixture.polls.length).toBeGreaterThan(0);
  cursor += 1;
  await fixture.polls.shift()!.fulfill({
    json: {
      cursor,
      events: [
        ticketChangeEvent('changed', { connection_id: 'git-local', native_id: letter, slug: `HS2-ROW${letter}` }),
      ],
      overflow: false,
    },
  });
}

function heldList(fixture: ListFixture) {
  let release: () => void = () => undefined;
  fixture.hold = new Promise<void>((done) => {
    release = done;
  });
  return () => {
    fixture.hold = undefined;
    release();
  };
}

const rowLocator = (page: Page, letter: string) =>
  page.locator(`[data-action="select-ticket-row"][data-ticket-slug="HS2-ROW${letter}"]`);

async function click(page: Page, letter: string, modifiers: Array<'Shift' | 'ControlOrMeta'> = []) {
  await rowLocator(page, letter).click({ modifiers });
}

/** The drawn rows, in order, and which of them are selected. */
async function expectSelection(page: Page, drawn: string[], selected: string[]) {
  const rows = page.locator('[data-component="summary-row"][data-ticket-slug]');
  await expect(rows).toHaveCount(drawn.length);
  if (drawn.length > 0)
    await expect
      .poll(() => rows.evaluateAll((elements) => elements.map((element) => element.getAttribute('data-ticket-slug'))))
      .toEqual(drawn.map((letter) => `HS2-ROW${letter}`));
  for (const letter of drawn)
    await expect(page.locator(`[data-component="summary-row"][data-ticket-slug="HS2-ROW${letter}"]`)).toHaveAttribute(
      'aria-selected',
      selected.includes(letter) ? 'true' : 'false',
    );
}

async function open(page: Page, rows: string[]) {
  await page.setViewportSize({ width: 1280, height: 800 });
  const fixture = await installList(page, rows);
  await page.goto('/');
  await openMockedProject(page);
  await expect(rowLocator(page, defined(rows[0]))).toBeVisible();
  await waitForSettledMotion(page);
  return fixture;
}

test('a held refresh that removes the range anchor makes the next Shift click a plain selection (HS2-98K3F2)', async ({
  page,
}) => {
  const fixture = await open(page, ['A', 'B', 'C', 'D', 'E']);
  await click(page, 'B');
  await click(page, 'C', ['Shift']);
  await expectSelection(page, ['A', 'B', 'C', 'D', 'E'], ['B', 'C']);

  // Another writer removes B; its refresh is held, so the rows and selection stay as drawn until it lands.
  const release = heldList(fixture);
  fixture.rows = ['A', 'C', 'D', 'E'];
  await deliverChange(fixture, 'B');
  await expectSelection(page, ['A', 'B', 'C', 'D', 'E'], ['B', 'C']);
  release();
  await expectSelection(page, ['A', 'C', 'D', 'E'], ['C']);

  // The anchor left with its row: Shift selects one row and re-anchors there.
  await click(page, 'E', ['Shift']);
  await expectSelection(page, ['A', 'C', 'D', 'E'], ['E']);
  await click(page, 'C', ['Shift']);
  await expectSelection(page, ['A', 'C', 'D', 'E'], ['C', 'D', 'E']);
  await waitForSettledMotion(page);
  await page.screenshot({ path: 'target/visual-captures/hs2-98k3f2-anchor-pruned-range.png' });
});

test('a refresh that removes selected rows keeps a live anchor for the next Shift click (HS2-98K3F2)', async ({
  page,
}) => {
  const fixture = await open(page, ['A', 'B', 'C', 'D', 'E']);
  await click(page, 'B');
  await click(page, 'C', ['Shift']);
  await expectSelection(page, ['A', 'B', 'C', 'D', 'E'], ['B', 'C']);

  // C leaves and N arrives between B and D; the anchor B stays.
  fixture.rows = ['A', 'B', 'N', 'D', 'E'];
  await deliverChange(fixture, 'C');
  await expectSelection(page, ['A', 'B', 'N', 'D', 'E'], ['B']);
  await click(page, 'D', ['Shift']);
  await expectSelection(page, ['A', 'B', 'N', 'D', 'E'], ['B', 'N', 'D']);

  // A toggled-off anchor whose selected rows all leave still ranges after the refresh.
  // A toggle click anchors on its row: add A, then toggle it off again, leaving anchor A over D alone.
  await click(page, 'D');
  await click(page, 'A', ['ControlOrMeta']);
  await expectSelection(page, ['A', 'B', 'N', 'D', 'E'], ['A', 'D']);
  await click(page, 'A', ['ControlOrMeta']);
  await expectSelection(page, ['A', 'B', 'N', 'D', 'E'], ['D']);
  fixture.rows = ['A', 'B', 'N', 'E'];
  await deliverChange(fixture, 'D');
  await expectSelection(page, ['A', 'B', 'N', 'E'], []);
  await click(page, 'N', ['Shift']);
  await expectSelection(page, ['A', 'B', 'N', 'E'], ['A', 'B', 'N']);
});

test('an emptied, then refilled list never restores the anchor (HS2-98K3F2)', async ({ page }) => {
  const fixture = await open(page, ['A', 'B', 'C']);
  await click(page, 'A');
  await click(page, 'B', ['Shift']);
  await expectSelection(page, ['A', 'B', 'C'], ['A', 'B']);

  fixture.rows = [];
  await deliverChange(fixture, 'A');
  await expect(page.locator('[data-component="summary-row"][data-ticket-slug]')).toHaveCount(0);
  // The same rows return: the refill is a fresh collection with nothing selected and no anchor.
  fixture.rows = ['A', 'B', 'C'];
  await deliverChange(fixture, 'A');
  await expectSelection(page, ['A', 'B', 'C'], []);
  await click(page, 'C', ['Shift']);
  await expectSelection(page, ['A', 'B', 'C'], ['C']);
  await click(page, 'A', ['Shift']);
  await expectSelection(page, ['A', 'B', 'C'], ['A', 'B', 'C']);
});

test('a search that narrows the rows in the middle of a range ranges over the drawn rows (HS2-98K3F2)', async ({
  page,
}) => {
  const fixture = await open(page, ['A', 'B', 'C', 'D', 'E']);
  await click(page, 'B');
  await click(page, 'C', ['Shift']);
  await expectSelection(page, ['A', 'B', 'C', 'D', 'E'], ['B', 'C']);

  // The search narrows to A, B, D: the Shift click ranges over what is drawn.
  fixture.searchRows = ['A', 'B', 'D'];
  await page.getByRole('button', { name: 'Search tickets' }).click();
  const search = page.getByRole('searchbox', { name: 'Search tickets' });
  await search.fill('row');
  await expectSelection(page, ['A', 'B', 'D'], ['B']);
  await click(page, 'D', ['Shift']);
  await expectSelection(page, ['A', 'B', 'D'], ['B', 'D']);

  // A search that hides the anchor: Shift falls back to a plain selection in the filtered rows.
  fixture.searchRows = ['A', 'D', 'E'];
  await search.fill('row e');
  await expectSelection(page, ['A', 'D', 'E'], ['D']);
  await click(page, 'E', ['Shift']);
  await expectSelection(page, ['A', 'D', 'E'], ['E']);

  // Clearing the search ranges from the new anchor across every row.
  await search.fill('');
  await expectSelection(page, ['A', 'B', 'C', 'D', 'E'], ['E']);
  await click(page, 'C', ['Shift']);
  await expectSelection(page, ['A', 'B', 'C', 'D', 'E'], ['C', 'D', 'E']);
});
