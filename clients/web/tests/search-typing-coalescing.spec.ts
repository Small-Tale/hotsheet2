import { expect, type Page, test } from '@playwright/test';

import { appRequests } from './app-requests';
import { openMockedProject } from './open-mocked-project';
import { mockProjectChannels } from './project-channels-fixture';

// HS2-XQ3FZW: typing into the workspace search paints the field at once and leaves the app alone
// until the typing pause, the first character included; Enter ends the pause, clearing is
// immediate, and no typed text or result is lost. Synthetic data only.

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
const row = (slug: string, title: string) => ({
  connection_id: 'git-local',
  native_id: slug,
  qualified_id: `git-local:${slug}`,
  id: slug,
  slug,
  title,
  category: 'feature',
  priority: 'default',
  status: 'not_started',
  up_next: false,
  feedback_needed: false,
  tags: [],
  blocked_by: [],
  claim_count: 0,
  created_at: '2026-09-01T00:00:00Z',
  updated_at: '2026-09-14T00:00:00Z',
});
const rows = [
  row('HS2-BADGE1', 'Badge spacing in the queue'),
  row('HS2-BADGE2', 'Badge contrast on dark rows'),
  row('HS2-BADGE3', 'Badge color for blocked work'),
  row('HS2-OTHER1', 'Unrelated queue work'),
  row('HS2-OTHER2', 'Another unrelated idea'),
  row('HS2-OTHER3', 'Sidebar width memory'),
];

/** Mock one project whose ticket endpoint filters titles by `text`, recording each searched text. */
async function mockProject(page: Page) {
  const searched: string[] = [];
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
    const ticketId = decodeURIComponent(path).match(/\/tickets\/([^/]+)$/)?.[1];
    if (ticketId && request.method() === 'GET') {
      const ticket = rows.find((item) => [item.id, item.native_id, item.qualified_id].includes(ticketId));
      return ticket
        ? route.fulfill({
            json: {
              ...ticket,
              store: ticket.connection_id,
              details: 'Synthetic search typing ticket details.',
              blocked_reason: null,
              concurrency_token: `token-${ticket.id}`,
              notes: [],
              attachments: [],
            },
          })
        : route.fulfill({ status: 404, json: { error: 'Synthetic ticket not found' } });
    }
    if (path.endsWith('/tickets') && request.method() === 'GET') {
      const text = url.searchParams.get('text') ?? '';
      // The result page reads 200 rows; the sidebar's per-view counts read their own 500-row pages.
      if (text && url.searchParams.get('page_size') === '200') searched.push(text);
      const items = rows.filter((ticket) => ticket.title.toLowerCase().includes(text.toLowerCase()));
      return route.fulfill({
        json: {
          items,
          counts: {
            total: rows.length,
            queued: rows.length,
            backlog: 0,
            archive: 0,
            trash: 0,
            open: rows.length,
            up_next: 0,
            active: 0,
            started: 0,
            completed_today: 0,
            completion_trend: [0, 0, 0, 0, 0, 0, 0],
          },
        },
      });
    }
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
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto('/');
  await openMockedProject(page);
  await expect(ticketRows(page)).toHaveCount(rows.length);
  const toolbar = page.locator('[data-component="toolbar"][aria-label="Workspace Toolbar"]');
  await toolbar.getByRole('button', { name: 'Search tickets' }).click();
  const search = toolbar.getByRole('searchbox', { name: 'Search tickets' });
  await expect(search).toBeFocused();
  return { searched, search };
}

const ticketRows = (page: Page) => page.locator('[data-component="ticket-list"] [data-action="select-ticket-row"]');
const badgeSlugs = ['HS2-BADGE1', 'HS2-BADGE2', 'HS2-BADGE3'];

/**
 * Sample the drawn row count and the app's render passes every frame from the next keydown, so a
 * test can prove the first keystroke left the list and the app render alone until the typing pause.
 */
interface RowSample {
  at: number;
  rows: number;
  passes: number;
}
type SamplingWindow = typeof window & {
  __rowSamples?: RowSample[];
  __hotsheetRenderMetrics?: { reset(): void; snapshot(): { passes: number } };
};
async function sampleRowsFromNextKey(page: Page) {
  await page.evaluate(() => {
    const probe = window as SamplingWindow;
    probe.__rowSamples = [];
    window.addEventListener(
      'keydown',
      () => {
        // Count from the key: the dev build's render metrics (HS2-X0A331) record each app render pass.
        probe.__hotsheetRenderMetrics?.reset();
        const start = performance.now();
        const sample = () => {
          const at = performance.now() - start;
          probe.__rowSamples!.push({
            at,
            rows: document.querySelectorAll('[data-component="ticket-list"] [data-action="select-ticket-row"]').length,
            passes: probe.__hotsheetRenderMetrics?.snapshot().passes ?? -1,
          });
          if (at < 150) requestAnimationFrame(sample);
        };
        sample();
      },
      { capture: true, once: true },
    );
  });
}
const rowSamples = (page: Page) => page.evaluate(() => (window as SamplingWindow).__rowSamples ?? []);

test('the first keystroke paints the field and leaves the list until the typing pause', async ({ page }) => {
  await page.clock.install();
  const { searched, search } = await mockProject(page);
  // HS2-FH88FS: advance the actual field and list through the virtual pre-pause frames,
  // independently of how many animation frames the host can render in 150 ms of wall time.
  await page.clock.pauseAt(Date.now() + 60_000);
  // HS2-47Q9PX: project startup can still be applying saved views after the first rows paint.
  // Arm the global render counter once the startup requests have settled.
  await expect(page.locator('[data-component="server-busy-bars"]')).toHaveAttribute('data-visible', 'false');
  await sampleRowsFromNextKey(page);
  await page.keyboard.type('b');
  // The field paints the typed character while the clock is still paused.
  await expect(search).toHaveText('b');
  await page.clock.runFor(149);
  // The pre-pause samples must include a frame after the keydown capture. No frame may lose rows
  // to the searching state, and the query must not have been issued yet.
  const beforePause = await rowSamples(page);
  expect(beforePause.some((sample) => sample.at > 0)).toBe(true);
  expect(beforePause.every((sample) => sample.rows === rows.length)).toBe(true);
  await expect(ticketRows(page)).toHaveCount(rows.length);
  expect(searched).toEqual([]);
  // HS2-HDX7PW: nor did the app render. Kerf beta.158's SearchField binds its empty/non-empty chrome in
  // place (KF-AYTQ2P), so the first character no longer re-renders the whole app.
  expect(beforePause.map((sample) => sample.passes)).toEqual(beforePause.map(() => 0));
  // Cross the 150 ms typing pause and its immediate search timer, then allow the response to paint.
  await page.clock.runFor(2);
  await expect.poll(() => searched).toEqual(['b']);
  await page.clock.resume();
  await expect(ticketRows(page)).toHaveCount(4);
  await expect(page.locator('[data-ticket-slug="HS2-OTHER1"]')).toHaveCount(0);
  expect(searched).toEqual(['b']);
});

test('fast typing then Enter searches the whole text once, at once', async ({ page }) => {
  const { searched, search } = await mockProject(page);
  // A paused clock separates "at once" from "at the 150 ms pause" without timing the machine.
  await page.clock.install();
  await page.clock.pauseAt(Date.now() + 60_000);
  await page.keyboard.type('badge');
  await expect(search).toHaveText('badge');
  await page.keyboard.press('Enter');
  // Enter ends the pause: only the 0 ms search timer has to run, far short of the pause.
  await page.clock.runFor(1);
  await expect.poll(() => searched).toEqual(['badge']);
  await page.clock.resume();
  await expect(ticketRows(page)).toHaveCount(3);
  for (const slug of badgeSlugs) await expect(page.locator(`[data-ticket-slug="${slug}"]`).first()).toBeVisible();
  // Typing again after Enter coalesces as before and keeps every character. The pause that Enter
  // ended never searches 'badge' a second time, which would show up before this search.
  await page.keyboard.type(' contrast');
  await page.keyboard.press('Enter');
  await expect(search).toHaveText('badge contrast');
  await expect(ticketRows(page)).toHaveCount(1);
  await expect(page.locator('[data-ticket-slug="HS2-BADGE2"]').first()).toBeVisible();
  expect(searched).toEqual(['badge', 'badge contrast']);
});

test('clearing restores the full list at once, and typing again starts a new search', async ({ page }) => {
  const { searched, search } = await mockProject(page);
  await page.keyboard.type('badge');
  await expect(ticketRows(page)).toHaveCount(3);
  // Clearing with the keyboard and with the field's clear control, twice, then refilling.
  for (const clear of ['keyboard', 'control', 'keyboard'] as const) {
    if (clear === 'keyboard') {
      await page.keyboard.press('ControlOrMeta+A');
      await page.keyboard.press('Backspace');
    } else await page.getByRole('button', { name: 'Clear search' }).click();
    await expect(ticketRows(page)).toHaveCount(rows.length);
    await search.click();
    await page.keyboard.type('unrelated');
    await expect(search).toHaveText('unrelated');
    await expect(ticketRows(page)).toHaveCount(2);
  }
  // A first character erased inside its pause never searches. The paused clock runs well past
  // the pause; the next real search would come after any search the erased character made.
  await page.keyboard.press('ControlOrMeta+A');
  await page.keyboard.press('Backspace');
  await expect(ticketRows(page)).toHaveCount(rows.length);
  await page.clock.install();
  await page.clock.pauseAt(Date.now() + 60_000);
  await page.keyboard.type('x');
  await page.keyboard.press('Backspace');
  await page.clock.runFor(1_000);
  await page.clock.resume();
  await expect(ticketRows(page)).toHaveCount(rows.length);
  await page.keyboard.type('sidebar');
  await expect(ticketRows(page)).toHaveCount(1);
  expect(searched).toEqual(['badge', 'unrelated', 'unrelated', 'unrelated', 'sidebar']);
});

test('Escape right after fast typing keeps the text and its results', async ({ page }) => {
  const { searched, search } = await mockProject(page);
  await page.keyboard.type('badge');
  await page.keyboard.press('Escape');
  await expect(search).toHaveText('badge');
  await expect(ticketRows(page)).toHaveCount(3);
  expect(searched).toEqual(['badge']);
  // Escape on the cleared field collapses it and the full list returns.
  await search.click();
  await page.keyboard.press('ControlOrMeta+A');
  await page.keyboard.press('Backspace');
  await page.keyboard.press('Escape');
  await expect(page.getByRole('searchbox', { name: 'Search tickets' })).toHaveCount(0);
  await expect(ticketRows(page)).toHaveCount(rows.length);
});

test('arrow keys move through the search results after fast typing', async ({ page }) => {
  const { search } = await mockProject(page);
  await page.keyboard.type('badge');
  await page.keyboard.press('Enter');
  await expect(ticketRows(page)).toHaveCount(3);
  const ordered = await ticketRows(page).evaluateAll((items) =>
    items.map((item) => item.closest('[data-ticket-slug]')?.getAttribute('data-ticket-slug')),
  );
  expect([...ordered].sort()).toEqual(badgeSlugs);
  await ticketRows(page).first().click();
  const selected = page.locator('[data-component="ticket-list"] [aria-selected="true"][data-ticket-slug]');
  await expect(selected).toHaveAttribute('data-ticket-slug', ordered[0]!);
  await page.keyboard.press('ArrowDown');
  await expect(selected).toHaveAttribute('data-ticket-slug', ordered[1]!);
  await page.keyboard.press('ArrowDown');
  await expect(selected).toHaveAttribute('data-ticket-slug', ordered[2]!);
  // The last result is the end: no unrelated ticket is reachable.
  await page.keyboard.press('ArrowDown');
  await expect(selected).toHaveAttribute('data-ticket-slug', ordered[2]!);
  await expect(search).toHaveText('badge');
});
